//! `polito courses config-dir`: the local folder of all the courses, or of
//! a whole course (the same as `lcd <path> /` in its shell).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use polito_students_core::config::Config;
use polito_students_core::{Environment, mirror, paths};

/// Key of the course itself among its remote paths.
const ROOT: &str = "/";

pub async fn run(
    env: &mut Environment,
    path: Option<PathBuf>,
    course: Option<&str>,
    unset: bool,
) -> Result<()> {
    let account = super::account().await?;
    let home = paths::home_dir();
    let dir = path
        .map(|path| absolute(&path, home.as_deref()))
        .transpose()?;

    // enough to print or remove, also for a course no longer in the career
    let known = course
        .filter(|_| dir.is_none())
        .and_then(|wanted| configured(&env.config, &account, wanted));
    let code = match (known, course) {
        (Some(code), _) => Some(code),
        (None, None) => None,
        (None, Some(wanted)) => {
            let client = super::authenticated_client(env).await?;
            let teachings = super::fetch_teachings(&client).await?;
            Some(super::select_course(&teachings, wanted)?.shortcode)
        }
    };
    let code = code.as_deref();

    if let Some(dir) = dir {
        env.update_config(|config| set(config, &account, code, dir.clone()))?;
        println!("{}", dir.display());
    } else if unset {
        if get(&env.config, &account, code).is_none() {
            bail!(
                "no local folder set for {}",
                code.unwrap_or("all the courses")
            );
        }
        env.update_config(|config| remove(config, &account, code))?;
    } else {
        match get(&env.config, &account, code) {
            Some(dir) => {
                // a course folder set with `lcd` can be relative to the account one
                let base = match code {
                    Some(_) => super::account_dir(&env.config, &account, home.as_deref())?,
                    None => home.clone(),
                };
                let shown = mirror::resolve(base.as_deref(), dir, home.as_deref());
                println!("{}", shown.as_deref().unwrap_or(dir).display());
            }
            None => println!("not set"),
        }
    }
    Ok(())
}

/// On the command line a relative path starts from where we are.
fn absolute(path: &Path, home: Option<&Path>) -> Result<PathBuf> {
    if path.as_os_str().is_empty() {
        bail!("empty local path");
    }
    let current = std::env::current_dir().context("cannot read the current directory")?;
    let dir = mirror::resolve(Some(&current), path, home)
        .context("cannot determine the home directory")?;
    if dir.exists() && !dir.is_dir() {
        bail!("{}: not a directory", dir.display());
    }
    Ok(dir)
}

/// Code of a course with a folder in the configuration.
fn configured(config: &Config, account: &str, wanted: &str) -> Option<String> {
    config
        .accounts
        .get(account)?
        .courses
        .keys()
        .find(|code| code.eq_ignore_ascii_case(wanted.trim()))
        .filter(|code| get(config, account, Some(code)).is_some())
        .cloned()
}

/// The folder of a course, or of all the courses without `code`.
fn get<'a>(config: &'a Config, account: &str, code: Option<&str>) -> Option<&'a Path> {
    match code {
        None => config.accounts.get(account)?.download_dir.as_deref(),
        Some(code) => config
            .course_items(account, code)?
            .get(ROOT)?
            .local
            .as_deref(),
    }
}

fn set(config: &mut Config, account: &str, code: Option<&str>, dir: PathBuf) {
    match code {
        None => {
            config
                .accounts
                .entry(account.to_owned())
                .or_default()
                .download_dir = Some(dir);
        }
        Some(code) => {
            config
                .course_items_mut(account, code)
                .entry(ROOT.to_owned())
                .or_default()
                .local = Some(dir);
        }
    }
}

/// The local name of the course and the folders below it are kept.
fn remove(config: &mut Config, account: &str, code: Option<&str>) {
    let Some(settings) = config.accounts.get_mut(account) else {
        return;
    };
    let Some(code) = code else {
        settings.download_dir = None;
        return;
    };
    let Some(items) = settings.courses.get_mut(code) else {
        return;
    };
    if let Some(root) = items.get_mut(ROOT) {
        root.local = None;
        if root.name.is_none() {
            items.remove(ROOT);
        }
    }
    if items.is_empty() {
        settings.courses.remove(code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "s123456";
    const WEB: Option<&str> = Some("01UDFYG");

    #[test]
    fn all_the_courses_and_one_course_are_independent() {
        let mut config = Config::default();
        set(&mut config, ME, None, PathBuf::from("/all"));
        set(&mut config, ME, WEB, PathBuf::from("/web"));
        assert_eq!(get(&config, ME, None), Some(Path::new("/all")));
        assert_eq!(get(&config, ME, WEB), Some(Path::new("/web")));
        assert_eq!(get(&config, ME, Some("02ABCDE")), None);
        assert_eq!(get(&config, "s654321", None), None);

        remove(&mut config, ME, None);
        assert_eq!(get(&config, ME, None), None);
        assert_eq!(get(&config, ME, WEB), Some(Path::new("/web")));
        remove(&mut config, ME, WEB);
        assert_eq!(config.course_items(ME, "01UDFYG"), None);
    }

    #[test]
    fn removing_keeps_the_other_settings_of_the_course() {
        let mut config = Config::default();
        set(&mut config, ME, WEB, PathBuf::from("/web"));
        let items = config.course_items_mut(ME, "01UDFYG");
        items.entry(ROOT.to_owned()).or_default().name = Some("web1".to_owned());
        items.entry("/slides".to_owned()).or_default().local = Some(PathBuf::from("/uni"));

        remove(&mut config, ME, WEB);
        assert_eq!(get(&config, ME, WEB), None);
        let items = config.course_items_mut(ME, "01UDFYG");
        assert_eq!(
            items.get(ROOT).and_then(|root| root.name.as_deref()),
            Some("web1")
        );
        assert!(items.contains_key("/slides"));
    }

    #[test]
    fn configured_courses_are_found_by_code() {
        let mut config = Config::default();
        set(&mut config, ME, WEB, PathBuf::from("/web"));
        assert_eq!(configured(&config, ME, "01udfyg").as_deref(), WEB);
        assert_eq!(configured(&config, ME, "*web*"), None);
        remove(&mut config, ME, WEB);
        assert_eq!(configured(&config, ME, "01udfyg"), None);
    }
}
