//! `polito courses`: the courses of the current career (SDK module `courses`).

mod complete;
mod shell;
mod sync;
mod transfer;
mod tree;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use globset::GlobBuilder;
use polito_students_core::config::Config;
use polito_students_core::polito_client::PolitoClient;
use polito_students_core::polito_client::courses::{
    CourseModuleTeachingPeriod, CourseModuleYear, CourseOverview,
};
use polito_students_core::{Environment, client, mirror, paths, secrets};

use crate::table::{EMPTY, Table};

#[derive(Debug, Subcommand)]
pub enum CoursesCommand {
    /// List the courses of the current career
    ///
    /// A course split into modules is followed by one row per module,
    /// named `<course>/<module>`.
    List,
    /// Browse and download the material of a course in an interactive shell
    ///
    /// Commands are read from standard input, so they can also be piped:
    /// `echo sync | polito courses files 01ABCDE`
    Files {
        /// Course or module, as shown by `polito courses list`: id, code, or
        /// a glob on the name, case insensitive (`'applicazioni web*'`; a
        /// module is `'<course>/<module>'`). It must match exactly one.
        course: String,
    },
    /// Download new and changed files of every course, where they have a
    /// local folder
    ///
    /// That is the remote folders given a local one with `lcd` in `polito
    /// courses files`, or all the material once `polito courses config-dir`
    /// is set. Files changed locally, or not downloaded by polito, are kept.
    Sync {
        /// Also overwrite files changed locally
        #[arg(short, long)]
        force: bool,
    },
    /// Print or set the local folder for the material of all the courses
    ///
    /// It belongs to the logged in account. Without it, only the remote
    /// folders given a local one (`lcd` in `polito courses files`) can be
    /// downloaded.
    ConfigDir { path: Option<PathBuf> },
}

pub async fn run(command: CoursesCommand, env: &mut Environment) -> Result<()> {
    // no request needed
    if let CoursesCommand::ConfigDir { path } = command {
        return config_dir(env, path).await;
    }

    let client = authenticated_client(env).await?;
    let courses = client
        .courses()
        .list()
        .await
        .context("cannot list the courses")?;
    let teachings = teachings(&courses);
    match command {
        CoursesCommand::List => list(&teachings),
        CoursesCommand::Files { course } => {
            let course = select_course(&teachings, &course)?;
            shell::run(&client, &course, env.clone(), account().await?).await
        }
        CoursesCommand::Sync { force } => {
            sync::run(&client, &teachings, env, &account().await?, force).await
        }
        CoursesCommand::ConfigDir { path } => config_dir(env, path).await,
    }
}

/// Username of the logged in account.
async fn account() -> Result<String> {
    let session = secrets::load_session()
        .await?
        .context("not logged in: run `polito auth login` first")?;
    Ok(session.username)
}

async fn config_dir(env: &mut Environment, path: Option<PathBuf>) -> Result<()> {
    let account = account().await?;
    let home = paths::home_dir();
    let Some(path) = path else {
        match account_dir(&env.config, &account, home.as_deref())? {
            Some(dir) => println!("{}", dir.display()),
            None => println!("not set"),
        }
        return Ok(());
    };
    // on the command line a relative path starts from where we are
    let current = std::env::current_dir().context("cannot read the current directory")?;
    let dir = mirror::resolve(Some(&current), &path, home.as_deref())
        .context("cannot determine the home directory")?;
    if dir.exists() && !dir.is_dir() {
        bail!("{}: not a directory", dir.display());
    }
    println!("{}", dir.display());
    env.update_config(|config| {
        config.accounts.entry(account).or_default().download_dir = Some(dir);
    })
}

/// The folder set with `config-dir`, absolute.
fn account_dir(config: &Config, account: &str, home: Option<&Path>) -> Result<Option<PathBuf>> {
    config
        .accounts
        .get(account)
        .and_then(|a| a.download_dir.as_deref())
        .map(|dir| mirror::resolve(home, dir, home).context("cannot determine the home directory"))
        .transpose()
}

async fn authenticated_client(env: &Environment) -> Result<PolitoClient> {
    let client = client::build(&env.config).await?;
    if !client.is_authenticated() {
        bail!("not logged in: run `polito auth login` first");
    }
    Ok(client)
}

/// A course, or one module of a course split into modules.
#[derive(Debug)]
struct Teaching {
    id: Option<i32>,
    shortcode: String,
    /// `<course>/<module>` for a module.
    name: String,
    /// Only courses have credits.
    cfu: Option<i32>,
    year: String,
    period: String,
    is_module: bool,
    /// Default local folders: the course, then the module.
    folder: Vec<String>,
}

/// Every course, each followed by its modules.
fn teachings(courses: &[CourseOverview]) -> Vec<Teaching> {
    let mut all = Vec::new();
    for course in courses {
        all.push(Teaching {
            id: course.id,
            shortcode: course.shortcode.clone(),
            name: course.name.clone(),
            cfu: Some(course.cfu),
            year: year(&course.year),
            period: period(&course.teaching_period),
            is_module: false,
            folder: vec![course.name.clone()],
        });
        for module in course.modules.iter().flatten() {
            all.push(Teaching {
                id: module.id,
                shortcode: module.shortcode.clone(),
                name: format!("{}/{}", course.name, module.name),
                cfu: None,
                year: year(&module.year),
                period: period(&module.teaching_period),
                is_module: true,
                folder: vec![course.name.clone(), module.name.clone()],
            });
        }
    }
    all
}

fn list(teachings: &[Teaching]) -> Result<()> {
    let mut table = Table::new(&["ID", "CODE", "CFU", "YEAR", "PERIOD", "NAME"]);
    for teaching in teachings {
        table.row([
            optional(teaching.id),
            teaching.shortcode.clone(),
            optional(teaching.cfu),
            teaching.year.clone(),
            teaching.period.clone(),
            teaching.name.clone(),
        ]);
    }
    table.print()
}

fn optional(value: Option<i32>) -> String {
    value.map_or_else(|| EMPTY.to_owned(), |v| v.to_string())
}

fn year(year: &CourseModuleYear) -> String {
    match year {
        CourseModuleYear::Integer(n) => n.to_string(),
        CourseModuleYear::String(s) => s.clone(),
    }
}

fn period(period: &CourseModuleTeachingPeriod) -> String {
    match period {
        CourseModuleTeachingPeriod::Integer(n) => n.to_string(),
        CourseModuleTeachingPeriod::String(s) => s.clone(),
    }
}

/// A course or module with a course page.
pub struct Course {
    pub id: i32,
    pub shortcode: String,
    pub name: String,
    pub folder: Vec<String>,
}

/// By id, else by code (case insensitive), else by a glob on the name
/// (case insensitive, `*` does not cross the `/` before a module).
fn select_course(teachings: &[Teaching], wanted: &str) -> Result<Course> {
    let wanted = wanted.trim();
    let by_id: Vec<&Teaching> = match wanted.parse::<i32>() {
        Ok(id) => teachings.iter().filter(|t| t.id == Some(id)).collect(),
        Err(_) => Vec::new(),
    };
    let found = if !by_id.is_empty() {
        by_id
    } else {
        let by_code: Vec<&Teaching> = teachings
            .iter()
            .filter(|t| t.shortcode.eq_ignore_ascii_case(wanted))
            .collect();
        if by_code.is_empty() {
            by_name(teachings, wanted)?
        } else {
            by_code
        }
    };

    // a course and its modules can share the code: the one with a page wins
    let with_page: Vec<&Teaching> = found.iter().copied().filter(|t| t.id.is_some()).collect();
    match (with_page.as_slice(), found.as_slice()) {
        ([one], _) => one.course(),
        ([], []) => bail!("no course matches {wanted}: see `polito courses list`"),
        ([], [one]) => {
            let modules: Vec<String> = modules_of(teachings, one)
                .map(|m| format!("  {}  {}", m.shortcode, m.name))
                .collect();
            if modules.is_empty() {
                bail!("{} has no course page", one.name);
            }
            bail!(
                "{} has no course page, its modules have:\n{}",
                one.name,
                modules.join("\n")
            )
        }
        ([], _) => bail!("no course matching {wanted} has a course page"),
        (many, _) => {
            let list: Vec<String> = many
                .iter()
                .map(|t| format!("  {}  {}  {}", optional(t.id), t.shortcode, t.name))
                .collect();
            bail!("{wanted}: ambiguous, it matches\n{}", list.join("\n"))
        }
    }
}

fn by_name<'a>(teachings: &'a [Teaching], pattern: &str) -> Result<Vec<&'a Teaching>> {
    let matcher = GlobBuilder::new(pattern)
        .case_insensitive(true)
        .literal_separator(true)
        .backslash_escape(true)
        .build()
        .with_context(|| format!("invalid pattern {pattern}"))?
        .compile_matcher();
    Ok(teachings
        .iter()
        .filter(|t| matcher.is_match(&t.name))
        .collect())
}

fn modules_of<'a>(
    teachings: &'a [Teaching],
    course: &'a Teaching,
) -> impl Iterator<Item = &'a Teaching> {
    let prefix = format!("{}/", course.name);
    teachings
        .iter()
        .filter(move |t| t.is_module && t.name.starts_with(&prefix))
}

impl Teaching {
    fn course(&self) -> Result<Course> {
        let id = self
            .id
            .with_context(|| format!("{} has no course page", self.name))?;
        Ok(Course {
            id,
            shortcode: self.shortcode.clone(),
            name: self.name.clone(),
            folder: self.folder.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use polito_students_core::polito_client::courses::CourseModuleOverview;

    use super::*;

    fn course(id: Option<i32>, shortcode: &str, name: &str) -> CourseOverview {
        CourseOverview {
            id,
            shortcode: shortcode.to_owned(),
            name: name.to_owned(),
            cfu: 6,
            ..Default::default()
        }
    }

    fn module(id: Option<i32>, shortcode: &str, name: &str) -> CourseModuleOverview {
        CourseModuleOverview {
            id,
            shortcode: shortcode.to_owned(),
            name: name.to_owned(),
            ..Default::default()
        }
    }

    fn sample() -> Vec<Teaching> {
        let mut split = course(None, "02GRSYG", "Programmazione di sistema");
        split.modules = Some(vec![
            module(Some(31), "02GRSYG", "Modulo A"),
            module(Some(32), "03GRSYG", "Modulo B"),
        ]);
        teachings(&[
            course(Some(10), "01UDFYG", "Applicazioni Web I"),
            course(Some(20), "01UDUYG", "Sicurezza dei sistemi informativi"),
            split,
            course(None, "23EBHYG", "Tesi"),
        ])
    }

    fn selected(wanted: &str) -> String {
        match select_course(&sample(), wanted) {
            Ok(course) => format!("{} {}", course.id, course.name),
            Err(e) => format!("error: {e}"),
        }
    }

    #[test]
    fn modules_follow_their_course() {
        let names: Vec<(String, Option<i32>)> =
            sample().into_iter().map(|t| (t.name, t.cfu)).collect();
        assert_eq!(
            names,
            [
                ("Applicazioni Web I".to_owned(), Some(6)),
                ("Sicurezza dei sistemi informativi".to_owned(), Some(6)),
                ("Programmazione di sistema".to_owned(), Some(6)),
                ("Programmazione di sistema/Modulo A".to_owned(), None),
                ("Programmazione di sistema/Modulo B".to_owned(), None),
                ("Tesi".to_owned(), Some(6)),
            ]
        );
    }

    #[test]
    fn select_by_id_or_code() {
        assert_eq!(selected("20"), "20 Sicurezza dei sistemi informativi");
        assert_eq!(selected("01udfyg"), "10 Applicazioni Web I");
        assert_eq!(selected("03GRSYG"), "32 Programmazione di sistema/Modulo B");
    }

    #[test]
    fn select_by_name_glob_case_insensitive() {
        assert_eq!(selected("applicazioni web i"), "10 Applicazioni Web I");
        assert_eq!(selected("*web*"), "10 Applicazioni Web I");
        assert_eq!(
            selected("programmazione*/*a"),
            "31 Programmazione di sistema/Modulo A"
        );
    }

    #[test]
    fn module_sharing_the_course_code_wins() {
        assert_eq!(selected("02GRSYG"), "31 Programmazione di sistema/Modulo A");
    }

    #[test]
    fn ambiguous_matches_are_listed() {
        // Tesi matches too, but has no page
        let expected = [
            "error: *i: ambiguous, it matches",
            "  10  01UDFYG  Applicazioni Web I",
            "  20  01UDUYG  Sicurezza dei sistemi informativi",
        ];
        assert_eq!(selected("*i"), expected.join("\n"));
    }

    #[test]
    fn course_without_page_points_to_its_modules() {
        assert_eq!(
            selected("programmazione di sistema"),
            "error: Programmazione di sistema has no course page, its modules have:\n  \
             02GRSYG  Programmazione di sistema/Modulo A\n  \
             03GRSYG  Programmazione di sistema/Modulo B"
        );
        assert_eq!(selected("tesi"), "error: Tesi has no course page");
    }

    #[test]
    fn no_match_is_an_error() {
        assert_eq!(
            selected("chimica"),
            "error: no course matches chimica: see `polito courses list`"
        );
        assert!(selected("x[").starts_with("error: invalid pattern"));
    }

    #[test]
    fn year_and_period_print_as_given() {
        assert_eq!(year(&CourseModuleYear::Integer(2)), "2");
        assert_eq!(year(&CourseModuleYear::String("1-2".to_owned())), "1-2");
        assert_eq!(period(&CourseModuleTeachingPeriod::Integer(1)), "1");
        assert_eq!(
            period(&CourseModuleTeachingPeriod::String("1-2".to_owned())),
            "1-2"
        );
    }
}
