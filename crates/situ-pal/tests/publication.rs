//! Atomic file publication and lock ownership.
use situ_pal::*;
use std::fs;
#[cfg(unix)]
use std::path::Path;
use tempfile::tempdir;

#[test]
fn private_replace_never_splits_hardlinks_or_clobbers_on_create() -> std::io::Result<()> {
    let dir = tempdir()?;
    let p = dir.path().join("ledger");
    publish_private(&p, b"one", false)?;
    assert!(is_private(&p)?);
    assert!(publish_private(&p, b"two", false).is_err());
    let alias = dir.path().join("alias");
    fs::hard_link(&p, &alias)?;
    assert_eq!(file_identity(&p)?, file_identity(&alias)?);
    assert_eq!(file_identity(&p)?.1, 2);
    assert!(publish_private(&p, b"other", true).is_err());
    assert_eq!(fs::read(&alias)?, b"one");
    fs::remove_file(alias)?;
    publish_private(&p, b"three", true)?;
    assert_eq!(fs::read(&p)?, b"three");
    assert!(is_private(&p)?);
    Ok(())
}
#[cfg(target_os = "macos")]
#[test]
fn private_entry_spelling_does_not_require_reading_file_contents() -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempdir()?;
    let p = dir.path().join("PrivateFile");
    fs::write(&p, b"private")?;
    fs::set_permissions(&p, fs::Permissions::from_mode(0o000))?;
    let expected = dir.path().canonicalize()?.join("PrivateFile");
    assert_eq!(entry(&p)?, expected);
    let alias = dir.path().join("privatefile");
    if alias.exists() {
        assert_eq!(entry(&alias)?, expected);
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn publication_operates_on_link_entries_not_destinations() -> std::io::Result<()> {
    let dir = tempdir()?;
    let p = dir.path().join("entry");
    let source = dir.path().join("source");
    fs::write(&source, b"data")?;
    publish_link(Path::new("source"), &p, false)?;
    assert!(publish_private(&p, b"replacement", true).is_err());
    publish_link(Path::new("missing"), &p, true)?;
    assert_eq!(entry(&p)?, dir.path().canonicalize()?.join("entry"));
    assert_eq!(fs::read_link(&p)?, Path::new("missing"));
    assert!(publish_materialized(&p, Path::new("source"), b"wrong", PublishMode::Private).is_err());
    assert_eq!(fs::read_link(&p)?, Path::new("missing"));
    publish_materialized(&p, Path::new("missing"), b"ready", PublishMode::Private)?;
    assert!(fs::symlink_metadata(&p)?.is_file());
    assert_eq!(fs::read(&p)?, b"ready");
    assert!(publish_checked(&p, b"wrong", PublishMode::Private, b"stale").is_err());
    assert_eq!(fs::read(&p)?, b"ready");
    assert_eq!(fs::read(source)?, b"data");
    Ok(())
}

#[cfg(unix)]
#[test]
fn default_publish_respects_umask_instead_of_forcing_private_mode() -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempdir()?;
    let regular = dir.path().join("regular");
    let baseline = dir.path().join("baseline");
    fs::write(&baseline, b"ok")?;
    publish(&regular, b"hello", false, PublishMode::Default)?;
    assert_eq!(
        fs::metadata(&regular)?.permissions().mode() & 0o777,
        fs::metadata(&baseline)?.permissions().mode() & 0o777
    );
    Ok(())
}
