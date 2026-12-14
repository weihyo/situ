use super::*;
use crate::{Cli, engine::run};
use clap::Parser;
use std::fmt::Write as _;

// Unit-test binary only. No fallback to the host's service manager.
pub(super) fn transport(j: &Job, method: &str, req: &Value) -> R<Value> {
    assert_eq!(req["isolated_home"], true);
    let home = Path::new(
        req["home"]
            .as_str()
            .ok_or_else(|| err("E_SERVICE_ANCHOR", &j.dir))?,
    );
    let registered = home.join(&j.plugin);
    let anchor: Value = serde_json::from_slice(&disk(fs::read(&registered), &registered)?)
        .map_err(|_| err("E_SERVICE_ANCHOR", &registered))?;
    if req["params"] != anchor {
        return Err(err("E_SERVICE_ANCHOR", &j.dir));
    }
    match method {
        "inspect" => Ok(json!({"status":"ok"})),
        "cleanup" => {
            disk(fs::remove_file(&registered), &registered)?;
            Ok(json!({"committed":true,"settled":true}))
        }
        _ => Err(err("E_PLUGIN_METHOD", &j.dir)),
    }
}

#[test]
fn removed_services_use_original_typed_anchors_at_inspect_and_cleanup() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let repo = temp.path().join("repo");
    let home = temp.path().join("home");
    fs::create_dir_all(repo.join("unit"))?;
    fs::create_dir(&home)?;
    fs::write(
        repo.join("situ.toml"),
        "repo_id='service'\n[units]\napp='unit'",
    )?;
    let mut manifest = "[unit]\nname='app'\n".to_owned();
    let services = ["launchd", "win-task", "systemd-user"];
    for plugin in services {
        let _ = writeln!(
            manifest,
            "[[effects]]\nname='{plugin}'\neffector='{plugin}'\non_remove='prune'\n[effects.params]\nname='{plugin}.test'\npath='/public/{plugin}'"
        );
        let mut params =
            json!({"name":format!("{plugin}.test"),"path":format!("/public/{plugin}")});
        if plugin == "launchd" {
            manifest.push_str("program_arguments=['/repo/app','--check']\n");
            params["program_arguments"] = json!(["/repo/app", "--check"]);
        }
        fs::write(home.join(plugin), params.to_string())?;
    }
    let path = repo.join("unit/unit.toml");
    fs::write(&path, manifest)?;
    let cli = Cli::parse_from([
        "situ",
        "--repo",
        repo.to_str()
            .ok_or_else(|| anyhow::anyhow!("invalid fixture path"))?,
        "--home",
        home.to_str()
            .ok_or_else(|| anyhow::anyhow!("invalid fixture path"))?,
        "apply",
    ]);
    let apply = || -> anyhow::Result<()> {
        let (report, code) = run(&cli, &cli.command).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        assert_eq!(code, 0, "{report}");
        Ok(())
    };
    apply()?;
    fs::write(path, "[unit]\nname='app'\n")?;
    apply()?;
    for plugin in services {
        assert!(!home.join(plugin).exists());
    }
    Ok(())
}
