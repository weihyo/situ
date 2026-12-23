use super::{
    Command, Context, Duration, Output, Path, PathBuf, Result, Service, V, bail, ensure, field, fs,
    json, receipt, run, status,
};
use std::{thread, time::Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LoadedState {
    argv_matches: bool,
    running: bool,
}

fn installed_plist(s: &Service<'_>) -> Result<(Vec<String>, Vec<PathBuf>)> {
    let installed = s
        .home
        .join("Library/LaunchAgents")
        .join(format!("{}.plist", s.name));
    ensure!(installed == s.path, "E_SERVICE_ANCHOR");
    let plist = plist::Value::from_file(&s.path)?;
    let dict = plist.as_dictionary().context("E_SERVICE_ANCHOR")?;
    ensure!(
        dict.get("Label").and_then(|v| v.as_string()) == Some(s.name),
        "E_SERVICE_ANCHOR"
    );
    let args = dict
        .get("ProgramArguments")
        .and_then(|v| v.as_array())
        .context("E_SERVICE_ANCHOR")?
        .iter()
        .map(|v| {
            v.as_string()
                .filter(|a| !a.contains(['\n', '\r']))
                .map(str::to_owned)
                .context("E_SERVICE_ANCHOR")
        })
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        !args.is_empty()
            && dict
                .get("Program")
                .is_none_or(|v| v.as_string() == Some(args[0].as_str())),
        "E_SERVICE_ANCHOR"
    );
    let repo_anchor = args.iter().map(Path::new).any(|a| {
        a.is_absolute()
            && a.canonicalize()
                .is_ok_and(|p| p.starts_with(&s.repo) && p.is_file())
    });
    let key_anchor = dict.get("X-Situ-Origin").and_then(|v| v.as_string()) == Some(s.origin);
    let env_anchor = dict
        .get("EnvironmentVariables")
        .and_then(|v| v.as_dictionary())
        .and_then(|env| env.get("SITU_ORIGIN"))
        .and_then(|v| v.as_string())
        == Some(s.origin);
    ensure!(repo_anchor || key_anchor || env_anchor, "E_SERVICE_ANCHOR");
    let log_paths = ["StandardOutPath", "StandardErrorPath"]
        .into_iter()
        .filter_map(|key| dict.get(key).and_then(|v| v.as_string()))
        .filter(|p| !p.is_empty() && !p.contains('\0'))
        .map(PathBuf::from)
        .collect();
    Ok((args, log_paths))
}

fn expected_arguments(p: &V) -> Result<Vec<String>> {
    let expected: Vec<String> = serde_json::from_value(p["program_arguments"].clone())?;
    ensure!(
        !expected.is_empty() && expected.iter().all(|a| !a.contains(['\n', '\r'])),
        "E_SERVICE_ANCHOR"
    );
    Ok(expected)
}

fn anchor(s: &Service<'_>, p: &V) -> Result<(Vec<String>, Vec<PathBuf>)> {
    let (args, log_paths) = installed_plist(s)?;
    let expected = expected_arguments(p)?;
    ensure!(args == expected, "E_SERVICE_ANCHOR");
    Ok((args, log_paths))
}

fn ensure_log_dirs(home: &Path, log_paths: &[PathBuf]) -> Result<()> {
    for log_path in log_paths {
        let Some(parent) = log_path.parent() else {
            continue;
        };
        if !parent.is_absolute() {
            continue;
        }
        let resolved = situ_pal::entry(parent).context("E_SERVICE_DISPATCH")?;
        if resolved.starts_with(home) && resolved != home {
            fs::create_dir_all(&resolved).context("E_SERVICE_DISPATCH")?;
        }
    }
    Ok(())
}

fn ctl(args: &[&str]) -> Result<Output> {
    let mut c = Command::new("/bin/launchctl");
    c.args(args).env("LC_ALL", "C");
    run(c, 15000)
}

fn parse_loaded_state(body: &str, expected_path: &str, argv: &[String]) -> Result<LoadedState> {
    let path = body
        .lines()
        .filter_map(|l| l.strip_prefix("\tpath = "))
        .collect::<Vec<_>>();
    ensure!(path == [expected_path], "E_SERVICE_ANCHOR");
    let loaded_args = body
        .split_once("\n\targuments = {\n")
        .and_then(|(_, v)| v.split_once("\n\t}"))
        .context("E_SERVICE_ANCHOR")?
        .0
        .lines()
        .map(|l| l.strip_prefix("\t\t").context("E_SERVICE_ANCHOR"))
        .collect::<Result<Vec<_>>>()?;
    let running = body.lines().any(|l| l.trim() == "state = running");
    Ok(LoadedState {
        argv_matches: loaded_args == argv,
        running,
    })
}

/// Returns `None` if not loaded, or `Some(LoadedState)` when loaded from `s.path`.
fn loaded(s: &Service<'_>, target: &str, argv: &[String]) -> Result<Option<LoadedState>> {
    let o = ctl(&["print", target])?;
    if !o.status.success() {
        let msg = std::str::from_utf8(&o.stderr)?;
        ensure!(
            msg.contains("Could not find service") && msg.contains(s.name),
            "E_SERVICE_PROBE"
        );
        return Ok(None);
    }
    let body = std::str::from_utf8(&o.stdout)?;
    let expected = s.path.to_str().context("E_SERVICE_ANCHOR")?;
    Ok(Some(parse_loaded_state(body, expected, argv)?))
}

fn bootstrap(domain: &str, path: &str) -> Result<()> {
    for attempt in 0..2 {
        let o = ctl(&["bootstrap", domain, path])?;
        if o.status.success() {
            return Ok(());
        }
        let stderr = std::str::from_utf8(&o.stderr).unwrap_or("");
        if attempt == 0 && stderr.to_ascii_lowercase().contains("already") {
            thread::sleep(Duration::from_millis(500));
            continue;
        }
        bail!("E_SERVICE_DISPATCH");
    }
    bail!("E_SERVICE_DISPATCH")
}

fn dispatch_inspect(
    service: &Service<'_>,
    r: &V,
    ensure_running: bool,
    probe: impl FnOnce(&[String]) -> Result<Option<LoadedState>>,
) -> Result<V> {
    let p = &r["params"];
    let args = if r["cleanup"].as_bool() != Some(true) && r["in_progress"].as_bool() != Some(true) {
        let (installed_args, _) = installed_plist(service)?;
        let expected = expected_arguments(p)?;
        if installed_args != expected {
            // Confirm any loaded job with this label still points at `service.path`.
            let _ = probe(&expected)?;
            let path = Path::new(field(p, "path")?);
            return Ok(json!({
                "status": "deferred",
                "after": path,
                "evidence": {"outdated_installed_definition": path},
            }));
        }
        installed_args
    } else {
        anchor(service, p)?.0
    };
    let state = probe(&args)?;
    let converged = matches!(state, Some(st) if st.argv_matches && (!ensure_running || st.running));
    let input_changed =
        r["input_changed"].as_bool().unwrap_or(false) && r["last_input_hash"].is_string();
    Ok(status(if converged && !input_changed {
        "ok"
    } else {
        "pending"
    }))
}

pub(super) fn dispatch(service: &Service<'_>, m: &str, r: &V) -> Result<V> {
    let p = &r["params"];
    let ensure_running = p
        .get("ensure_running")
        .and_then(V::as_bool)
        .unwrap_or(false);
    let domain = format!("gui/{}", rustix::process::getuid().as_raw());
    let target = format!("{domain}/{}", service.name);
    if m == "inspect" {
        return dispatch_inspect(service, r, ensure_running, |argv| {
            loaded(service, &target, argv)
        });
    }
    let (args, log_paths) = anchor(service, p)?;
    let state = loaded(service, &target, &args)?;
    let converged = |st: Option<LoadedState>| matches!(st, Some(st) if st.argv_matches && (!ensure_running || st.running));
    let input_changed =
        r["input_changed"].as_bool().unwrap_or(false) && r["last_input_hash"].is_string();
    if m == "cleanup" {
        if state.is_none() {
            return Ok(receipt(true));
        }
        ensure!(anchor(service, p)?.0 == args, "E_SERVICE_ANCHOR");
        let path = service.path.to_str().context("E_SERVICE_ANCHOR")?;
        let o = ctl(&["bootout", &domain, path])?;
        ensure!(o.status.success(), "E_SERVICE_DISPATCH");
        return Ok(receipt(loaded(service, &target, &args)?.is_none()));
    }
    if converged(state) && !input_changed {
        return Ok(receipt(true));
    }
    ensure!(anchor(service, p)?.0 == args, "E_SERVICE_ANCHOR");
    let path = service.path.to_str().context("E_SERVICE_ANCHOR")?;
    if state.is_some() {
        let out = ctl(&["bootout", &domain, path])?;
        ensure!(out.status.success(), "E_SERVICE_DISPATCH");
    }
    ensure_log_dirs(&service.home, &log_paths)?;
    bootstrap(&domain, path)?;
    if ensure_running {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if converged(loaded(service, &target, &args)?) {
                return Ok(receipt(true));
            }
            if Instant::now() >= deadline {
                return Ok(receipt(false));
            }
            thread::sleep(Duration::from_millis(200));
        }
    }
    Ok(receipt(converged(loaded(service, &target, &args)?)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn installed_plist_must_name_repo_program_and_match_all_arguments() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let home = sandbox.path().canonicalize()?;
        let repo = home.join("repo");
        let dir = home.join("Library/LaunchAgents");
        fs::create_dir(&repo)?;
        fs::create_dir_all(&dir)?;
        let program = repo.join("fixture");
        fs::write(&program, b"fixture")?;
        let path = dir.join("example.plist");
        let req = json!({"home":home,"repo":repo,"repo_id":"example","params":{"name":"example","path":path,"program_arguments":[program,"--check"]}});
        let mut plist = plist::Dictionary::new();
        plist.insert("Label".into(), plist::Value::String("example".into()));
        plist.insert(
            "ProgramArguments".into(),
            plist::Value::Array(vec![
                plist::Value::String(
                    program
                        .to_str()
                        .ok_or_else(|| anyhow::anyhow!("invalid fixture path"))?
                        .into(),
                ),
                plist::Value::String("--check".into()),
            ]),
        );
        plist::Value::Dictionary(plist.clone()).to_file_xml(&path)?;
        let s = Service::from_req(&req)?;
        assert!(anchor(&s, &req["params"]).is_ok());
        plist.insert(
            "Program".into(),
            plist::Value::String(home.join("foreign").display().to_string()),
        );
        plist::Value::Dictionary(plist).to_file_xml(&path)?;
        assert_eq!(
            anchor(&s, &req["params"])
                .err()
                .ok_or_else(|| anyhow::anyhow!("expected failure"))?
                .to_string(),
            "E_SERVICE_ANCHOR"
        );
        let other = dir.join("foreign.plist");
        fs::rename(&path, &other)?;
        std::os::unix::fs::symlink(other, &path)?;
        assert!(Service::from_req(&req).is_err());
        Ok(())
    }

    #[test]
    fn installed_plist_can_anchor_external_binary_with_origin_marker() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let home = sandbox.path().canonicalize()?;
        let repo = home.join("repo");
        let dir = home.join("Library/LaunchAgents");
        fs::create_dir(&repo)?;
        fs::create_dir_all(&dir)?;
        let path = dir.join("brew.plist");
        let req = json!({"home":home,"repo":repo,"repo_id":"dotfiles","params":{"name":"brew","path":path,"program_arguments":["/usr/bin/true","--flag"]}});
        let mut plist = plist::Dictionary::new();
        plist.insert("Label".into(), plist::Value::String("brew".into()));
        plist.insert(
            "ProgramArguments".into(),
            plist::Value::Array(vec![
                plist::Value::String("/usr/bin/true".into()),
                plist::Value::String("--flag".into()),
            ]),
        );
        plist::Value::Dictionary(plist.clone()).to_file_xml(&path)?;
        let s = Service::from_req(&req)?;
        assert!(anchor(&s, &req["params"]).is_err());
        plist.insert(
            "X-Situ-Origin".into(),
            plist::Value::String("dotfiles".into()),
        );
        plist::Value::Dictionary(plist).to_file_xml(&path)?;
        assert!(anchor(&s, &req["params"]).is_ok());
        Ok(())
    }

    #[test]
    fn parse_loaded_state_tracks_running_status_and_argv() -> Result<()> {
        let path = "/Users/demo/Library/LaunchAgents/demo.plist";
        let running_body = format!(
            "gui/501/demo = {{\n\tstate = running\n\tpath = {path}\n\targuments = {{\n\t\t/usr/bin/true\n\t\t--watch\n\t}}\n}}"
        );
        let argv = vec!["/usr/bin/true".to_owned(), "--watch".to_owned()];
        assert_eq!(
            parse_loaded_state(&running_body, path, &argv)?,
            LoadedState {
                argv_matches: true,
                running: true,
            }
        );

        let waiting_body = running_body.replace("state = running", "state = waiting");
        assert_eq!(
            parse_loaded_state(&waiting_body, path, &argv)?,
            LoadedState {
                argv_matches: true,
                running: false,
            }
        );

        let stale_argv = vec!["/usr/bin/true".to_owned(), "--old".to_owned()];
        assert_eq!(
            parse_loaded_state(&running_body, path, &stale_argv)?,
            LoadedState {
                argv_matches: false,
                running: true,
            }
        );

        assert_eq!(
            parse_loaded_state(&running_body, "/other/demo.plist", &argv)
                .err()
                .ok_or_else(|| anyhow::anyhow!("expected failure"))?
                .to_string(),
            "E_SERVICE_ANCHOR"
        );
        Ok(())
    }

    #[test]
    fn inspect_defers_anchored_outdated_plist_and_rejects_foreign_or_cleanup() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let home = sandbox.path().canonicalize()?;
        let repo = home.join("repo");
        let dir = home.join("Library/LaunchAgents");
        fs::create_dir(&repo)?;
        fs::create_dir_all(&dir)?;
        let label = format!("situ.test.outdated.{}", std::process::id());
        let path = dir.join(format!("{label}.plist"));
        let mut plist = plist::Dictionary::new();
        plist.insert("Label".into(), plist::Value::String(label.clone()));
        plist.insert(
            "X-Situ-Origin".into(),
            plist::Value::String("dotfiles".into()),
        );
        plist.insert(
            "ProgramArguments".into(),
            plist::Value::Array(vec![
                plist::Value::String("/usr/bin/true".into()),
                plist::Value::String("--old".into()),
            ]),
        );
        plist::Value::Dictionary(plist.clone()).to_file_xml(&path)?;

        let req = json!({
            "home": home,
            "repo": repo,
            "repo_id": "dotfiles",
            "params": {
                "name": label,
                "path": path,
                "program_arguments": ["/usr/bin/true", "--new"],
            },
        });
        let s = Service::from_req(&req)?;
        let resp = dispatch_inspect(&s, &req, true, |_| {
            Ok(Some(LoadedState {
                argv_matches: false,
                running: true,
            }))
        })?;
        assert_eq!(resp["status"], "deferred");
        assert_eq!(resp["after"], json!(path));
        assert_eq!(
            resp["evidence"]["outdated_installed_definition"],
            json!(path)
        );

        assert_eq!(
            dispatch_inspect(&s, &req, true, |_| bail!("E_SERVICE_ANCHOR"))
                .err()
                .ok_or_else(|| anyhow::anyhow!("expected E_SERVICE_ANCHOR for foreign loaded job"))?
                .to_string(),
            "E_SERVICE_ANCHOR"
        );

        for flag in ["cleanup", "in_progress"] {
            let mut strict = req.clone();
            strict[flag] = json!(true);
            assert_eq!(
                dispatch_inspect(&s, &strict, true, |_| Ok(None))
                    .err()
                    .ok_or_else(|| anyhow::anyhow!("expected E_SERVICE_ANCHOR for {flag}"))?
                    .to_string(),
                "E_SERVICE_ANCHOR"
            );
        }

        plist.remove("X-Situ-Origin");
        plist::Value::Dictionary(plist).to_file_xml(&path)?;
        assert_eq!(
            dispatch_inspect(&s, &req, true, |_| Ok(None))
                .err()
                .ok_or_else(|| anyhow::anyhow!("expected E_SERVICE_ANCHOR for foreign plist"))?
                .to_string(),
            "E_SERVICE_ANCHOR"
        );
        Ok(())
    }

    #[test]
    fn ensure_log_dirs_creates_only_parents_inside_home() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let root = sandbox.path().canonicalize()?;
        let home = root.join("home");
        let outside = root.join("outside");
        fs::create_dir(&home)?;
        let inside_log = home.join("Library/Logs/app/agent.log");
        let outside_log = outside.join("nested/agent.log");
        ensure_log_dirs(&home, &[inside_log.clone(), outside_log.clone()])?;
        assert!(
            inside_log
                .parent()
                .ok_or_else(|| anyhow::anyhow!("invalid fixture path"))?
                .is_dir()
        );
        assert!(
            !outside_log
                .parent()
                .ok_or_else(|| anyhow::anyhow!("invalid fixture path"))?
                .exists()
        );
        Ok(())
    }
}
