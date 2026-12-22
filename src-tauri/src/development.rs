//! Development mode builds a trusted local checkout, never agent-supplied commands.
mod proposal;

use crate::setup::display_path;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
use tempfile::TempDir;

const LETTER: &str = "src-tauri/src/documents/letter.rs";
const GRAMMAR: &str = "src-tauri/src/documents/letter/grammar.rs";
const TARGET: &str = "src-tauri/target";
const EXE: &str = "jobfinder.exe";
const NPM: &str = if cfg!(windows) { "npm.cmd" } else { "npm" };
const INVALID: &str = "Select the root of a local jobFinder Git source checkout.";
const CHANGED: &str = "The source checkout changed or has local edits. Use a clean checkout.";
const ISOLATION: &str = "Could not isolate the generator changes in a detached Git worktree.";
const BUILD: &str = "The frontend and Windows app rebuild did not produce a verified executable.";
const PUBLISH: &str = "Could not save the verified application in the checkout's build folder.";
const SCORECARD: &[&str] = &[
    "clar_ai",
    "clean_de",
    "clean_en",
    "innosolv_de",
    "innosolv_en",
];
const STATUS: &[&str] = &["status", "--porcelain=v1", "--untracked-files=normal"];
const ATTEMPTS: usize = 4;

fn command(cwd: &Path, program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.current_dir(cwd).stdin(Stdio::null());
    // Neither a parent Git process nor the optional database integration tests
    // should redirect writes to the original checkout or an external database.
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if name.starts_with("GIT_") || name.starts_with("JOBFINDER_") {
            cmd.env_remove(key);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    cmd
}

fn git(cwd: &Path, args: &[&str]) -> Result<String, &'static str> {
    let out = command(cwd, "git")
        .args([
            "--no-optional-locks",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
        ])
        .args(args)
        .output()
        .map_err(|_| ISOLATION)?;
    if !out.status.success() {
        return Err(ISOLATION);
    }
    String::from_utf8(out.stdout).map_err(|_| ISOLATION)
}

// Reject redirected files and junctions in their parent paths, including target/.
fn local(root: &Path, relative: &str) -> Result<PathBuf, &'static str> {
    let path = root.canonicalize().map_err(|_| INVALID)?.join(relative);
    if path.canonicalize().map_err(|_| INVALID)? != path {
        return Err(INVALID);
    }
    Ok(root.join(relative))
}

fn source(root: &Path, name: &str) -> Result<String, &'static str> {
    let file = local(root, name)?;
    if !fs::metadata(&file).is_ok_and(|m| m.is_file() && m.len() <= 256 * 1024) {
        return Err(INVALID);
    }
    Ok(fs::read_to_string(file)
        .map_err(|_| INVALID)?
        .replace("\r\n", "\n"))
}

pub(crate) fn validate(root: &Path) -> Result<(), String> {
    if !root.is_absolute() || !root.join(".git").exists() {
        return Err(INVALID.into());
    }
    let top = git(root, &["rev-parse", "--show-toplevel"]).map_err(|_| INVALID)?;
    if Path::new(top.trim_end())
        .canonicalize()
        .map_err(|_| INVALID)?
        != root.canonicalize().map_err(|_| INVALID)?
    {
        return Err(INVALID.into());
    }
    let files = [
        ("package.json", "\"name\": \"jobfinder\""),
        (
            "src-tauri/tauri.conf.json",
            "\"identifier\": \"local.jobfinder.desktop\"",
        ),
        ("src-tauri/Cargo.toml", "name = \"jobfinder\""),
        ("src-tauri/src/main.rs", "mod documents;"),
        (
            "src-tauri/src/documents/scorecard.rs",
            "scorecard_clean_en:",
        ),
        (LETTER, "enum TemplateId"),
    ];
    let mut args = vec!["ls-tree", "HEAD", "--"];
    args.extend(files.iter().map(|(path, _)| *path));
    let tree = git(root, &args).map_err(|_| INVALID)?;
    for (file, marker) in files {
        if !tree
            .lines()
            .any(|line| line.starts_with("100644 blob ") && line.ends_with(&format!("\t{file}")))
            || !source(root, file)?.contains(marker)
        {
            return Err(INVALID.into());
        }
    }
    Ok(())
}

fn clean_head(root: &Path) -> Result<String, &'static str> {
    let head = git(root, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    if !git(root, STATUS)?.is_empty() {
        return Err(CHANGED);
    }
    Ok(head.trim().to_owned())
}

struct Worktree<'a> {
    root: &'a Path,
    dir: TempDir,
    path: String,
    attached: bool,
}

impl<'a> Worktree<'a> {
    fn new(root: &'a Path, head: &str) -> Result<Self, &'static str> {
        // A checkout link can redirect npm or Cargo even before any proposal arrives.
        if git(root, &["ls-tree", "-r", head])?.lines().any(|entry| {
            entry.starts_with("120000 ")
                || entry.starts_with("160000 ")
                || entry.contains("\tsrc-tauri/target/")
                || entry.contains("\tdist/")
        }) {
            return Err(ISOLATION);
        }
        let dir = tempfile::tempdir().map_err(|_| ISOLATION)?;
        let parent = dir.path().canonicalize().map_err(|_| ISOLATION)?;
        if parent.starts_with(root.canonicalize().map_err(|_| INVALID)?) {
            return Err(ISOLATION);
        }
        let path = display_path(&parent.join("src"));
        if path.is_empty() {
            return Err(ISOLATION);
        }
        // Tauri writes Cargo.toml with LF. A CRLF checkout would show an extra
        // modified file in porcelain status even when its Git diff is empty.
        git(
            root,
            &[
                "-c",
                "core.autocrlf=false",
                "worktree",
                "add",
                "--detach",
                &path,
                head,
            ],
        )?;
        let work = Self {
            root,
            dir,
            path,
            attached: true,
        };
        if clean_head(Path::new(&work.path))? != head {
            return Err(ISOLATION);
        }
        Ok(work)
    }

    fn remove(&mut self) -> Result<(), &'static str> {
        if self.attached {
            self.attached = false;
            git(self.root, &["worktree", "remove", "--force", &self.path]).map_err(|_| {
                "Could not remove the temporary worktree. Check Git worktrees and file locks."
            })?;
        }
        Ok(())
    }
}

impl Drop for Worktree<'_> {
    fn drop(&mut self) {
        // Cancellation may bypass normal (checked) cleanup.
        let _ = self.remove();
    }
}

async fn run(cwd: &Path, program: &str, args: &[&str]) -> Result<Output, &'static str> {
    let mut cmd = command(cwd, program);
    // Windows may supply 8.3 TEMP paths which break canonical-path tests.
    let temp = cwd.parent().ok_or(ISOLATION)?;
    cmd.args(args)
        .env("TEMP", temp)
        .env("TMP", temp)
        .env("CARGO_TARGET_DIR", cwd.join(TARGET));
    tokio::process::Command::from(cmd)
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|_| "Could not run the required development tools. Check Node, npm and Cargo.")
}

async fn prepare(cwd: &Path) -> Result<(), &'static str> {
    if !run(
        cwd,
        NPM,
        &["ci", "--ignore-scripts", "--no-audit", "--no-fund"],
    )
    .await?
    .status
    .success()
    {
        return Err("Could not install the locked frontend dependencies.");
    }
    if !run(cwd, NPM, &["run", "desktop:icons"])
        .await?
        .status
        .success()
    {
        return Err("Could not generate the desktop icons.");
    }
    Ok(())
}

fn check_tests(success: bool, stdout: &str, regression: &str) -> Result<(), &'static str> {
    let passed = |test: &str| {
        let line = format!("test {test} ... ok");
        stdout.lines().any(|s| s == line)
    };
    if !passed(regression) {
        return Err("The corrected generator did not pass its new regression test.");
    }
    if !SCORECARD
        .iter()
        .all(|id| passed(&format!("documents::scorecard::scorecard_{id}")))
    {
        return Err(
            "The Scorecard did not pass in full. Preserve sourced wording, language and length.",
        );
    }
    if !success {
        return Err("The existing Rust suite failed. Preserve existing behavior and assertions.");
    }
    Ok(())
}

async fn verify(cwd: &Path, change: &proposal::Candidate) -> Result<(), &'static str> {
    let file = local(cwd, change.file)?;
    let mut args = vec![
        "test",
        "--locked",
        "--manifest-path",
        "src-tauri/Cargo.toml",
        "-j",
        "2",
        "--",
        "--format",
        "pretty",
    ];
    fs::write(&file, &change.original_with_test).map_err(|_| ISOLATION)?;
    let full = args.len();
    args.extend(["--exact", &change.test]);
    let red = run(cwd, "cargo", &args).await?;
    let failed = format!("test {} ... FAILED", change.test);
    if red.status.success()
        || !String::from_utf8_lossy(&red.stdout)
            .lines()
            .any(|s| s == failed)
    {
        return Err(
            "The new regression test did not reproduce a failure on the original generator.",
        );
    }
    fs::write(local(cwd, change.file)?, &change.fixed).map_err(|_| ISOLATION)?;
    let tests = run(cwd, "cargo", &args[..full]).await?;
    check_tests(
        tests.status.success(),
        &String::from_utf8_lossy(&tests.stdout),
        &change.test,
    )?;
    // npm run build runs Tauri's beforeBuildCommand (typecheck + Vite) and embeds dist.
    let mut magic = [0; 2];
    if !run(cwd, NPM, &["run", "build"]).await?.status.success()
        || !local(cwd, "dist/index.html")
            .is_ok_and(|p| p.metadata().is_ok_and(|m| m.is_file() && m.len() > 0))
        || fs::File::open(executable(cwd)?)
            .and_then(|mut file| file.read_exact(&mut magic))
            .is_err()
        || &magic != b"MZ"
    {
        return Err(BUILD);
    }
    Ok(())
}

async fn attempts(
    cwd: &Path,
    language: &str,
    defects: &str,
    model: Option<&str>,
) -> Result<(&'static str, String), String> {
    let task = format!("{language} cover letters:\n{defects}");
    let letter = source(cwd, LETTER)?;
    let grammar = if letter.contains("mod grammar;") {
        source(cwd, GRAMMAR)?
    } else {
        String::new()
    };
    prepare(cwd).await?;
    let mut diagnostic = "None";
    let mut rejected = String::new();
    for _ in 0..ATTEMPTS {
        let prompt = proposal::prompt(
            &letter,
            &grammar,
            &task,
            &format!("{diagnostic} {rejected}"),
        );
        let Ok(reply) = crate::opencode::feedback_text(cwd, &prompt, model).await else {
            diagnostic = "OpenCode did not return a generator proposal.";
            continue;
        };
        let change = match proposal::candidate(&letter, &grammar, &reply, language) {
            Ok(change) => change,
            Err(error) => {
                diagnostic = error;
                continue;
            }
        };
        let file = change.file;
        if let Err(error) = verify(cwd, &change).await {
            diagnostic = error;
            rejected = reply;
            git(cwd, &["restore", "--source=HEAD", "--worktree", "--", file])?;
            if !git(cwd, STATUS)?.is_empty() {
                return Err(ISOLATION.into());
            }
        } else {
            if source(cwd, file)? != change.fixed {
                return Err(ISOLATION.into());
            }
            return Ok((file, if file == LETTER { letter } else { grammar }));
        }
    }
    Err(format!(
        "{ATTEMPTS} generator attempts failed. {diagnostic}"
    ))
}

fn executable(cwd: &Path) -> Result<PathBuf, &'static str> {
    local(cwd, &format!("{TARGET}/release/{EXE}")).map_err(|_| BUILD)
}

fn stage(root: &Path, cwd: &Path) -> Result<TempDir, &'static str> {
    local(root, "src-tauri")?;
    if !root.join(TARGET).exists() {
        fs::create_dir(root.join(TARGET)).map_err(|_| PUBLISH)?;
    }
    let target = local(root, TARGET).map_err(|_| PUBLISH)?;
    // Never overwrite the running Windows executable, even on a subsequent rebuild.
    let output = tempfile::Builder::new()
        .prefix("feedback-")
        .tempdir_in(target)
        .map_err(|_| PUBLISH)?;
    fs::copy(executable(cwd)?, output.path().join(EXE)).map_err(|_| PUBLISH)?;
    Ok(output)
}

pub(crate) async fn improve(
    root: &Path,
    language: &str,
    defects: &str,
    model: Option<&str>,
) -> Result<String, String> {
    validate(root)?;
    let head = clean_head(root)?;
    let mut work = Worktree::new(root, &head)?;
    let result = attempts(Path::new(&work.path), language, defects, model).await;
    let (file, original) = match result {
        Ok(verified) => verified,
        Err(error) => {
            work.remove()?;
            return Err(error);
        }
    };
    publish(work, &head, file, &original)
}

fn publish(
    mut work: Worktree<'_>,
    head: &str,
    file: &str,
    original: &str,
) -> Result<String, String> {
    let root = work.root;
    let cwd = Path::new(&work.path);
    let patch = display_path(&work.dir.path().join("verified.patch"));
    let result: Result<_, String> = (|| {
        if clean_head(root)? != head || source(root, file)? != original {
            return Err(CHANGED.into());
        }
        if git(cwd, STATUS)?.trim_end() != format!(" M {file}")
            || git(cwd, &["rev-parse", "HEAD"])?.trim() != head
        {
            return Err(ISOLATION.into());
        }
        // Full context also rejects a concurrent edit outside the changed lines.
        let diff = git(
            cwd,
            &[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--unified=100000",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                "HEAD",
                "--",
                file,
            ],
        )?;
        if !diff.starts_with(&format!("diff --git a/{file} b/{file}\n")) {
            return Err(ISOLATION.into());
        }
        fs::write(&patch, diff).map_err(|_| ISOLATION)?;
        Ok(stage(root, cwd)?)
    })();
    work.remove()?;
    let output = result?;
    let include = format!("--include={file}");
    let mut apply = vec!["apply", "--whitespace=error", &include, &patch, "--check"];
    git(root, &apply).map_err(|_| CHANGED)?;
    apply.pop();
    if clean_head(root)? != head || source(root, file)? != original {
        return Err(CHANGED.into());
    }
    git(root, &apply)
        .map_err(|_| "Could not apply the verified change. Check source file locks.")?;
    let binary = output.keep().join(EXE);
    Ok(format!("Verified {file} and its new regression test. Rust tests and Scorecard passed. Restart with the rebuilt app: {}", display_path(&binary)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PATTERNS: &str = r#"    fn german_pattern(self) -> &'static str {
        match self {
            Self::RoleCompanyOpening => "ich bewerbe mich bei {} als {}.",
        }
    }

#[test]
fn existing() { assert!(true); }
"#;

    #[test]
    fn template_and_fictional_case_keep_slot_order_and_existing_tests() {
        let response = json!({"file":LETTER, "edits":[{
            "kind":"german", "from":"ich bewerbe mich bei {} als {}.",
            "to":"bei {} bewerbe ich mich als {}."
        }]})
        .to_string();
        assert!(proposal::candidate(PATTERNS, "", &response, "english").is_err());
        let change = proposal::candidate(PATTERNS, "", &response, "german").unwrap();
        assert!(change.original_with_test.starts_with(PATTERNS));
        assert!(change.fixed.contains("fn existing() { assert!(true); }"));
        assert!(change
            .fixed
            .contains("bei Example AG bewerbe ich mich als Tester."));
        assert!(change
            .fixed
            .contains("Self::RoleCompanyOpening => \"bei {}"));
        assert_eq!(change.test, "documents::letter::review_regression_0");
    }

    #[test]
    fn missing_verb_adds_current_and_past_regressions_but_cannot_replace_a_rule() {
        let grammar = "fn verb(word: &str) -> Option<(&'static str, &'static str)> {\n    Some(match word {\n        _ => return None,\n    })\n}\n";
        let response = json!({"file":GRAMMAR,"edits":[{
            "kind":"verb","from":"assembling","to":"assemble","past":"assembled"
        }]})
        .to_string();
        assert!(proposal::candidate("", grammar, &response, "german").is_err());
        let change = proposal::candidate("", grammar, &response, "english").unwrap();
        assert_eq!(change.file, GRAMMAR);
        assert!(change
            .fixed
            .contains("\"assembling\" => (\"assemble\", \"assembled\")"));
        assert!(change
            .original_with_test
            .contains("assemble sample widgets"));
        assert!(change
            .original_with_test
            .contains("assembled sample widgets"));
        assert!(proposal::candidate("", &change.fixed, &response, "english").is_err());
    }

    #[test]
    fn proposals_cannot_supply_paths_code_commands_or_weaker_tests() {
        let edit = json!({"kind":"german","from":"ich bewerbe mich bei {} als {}.","to":"bei {} bewerbe ich mich als {}."});
        for invalid in [
            json!({"file":"../letter.rs","edits":[edit]}),
            json!({"file":"src-tauri/src/documents/scorecard.rs","edits":[edit]}),
            json!({"file":LETTER,"edits":[edit],"command":"run"}),
            json!({"file":LETTER,"edits":[edit],"tests":[]}),
            json!({"file":LETTER,"edits":vec![edit.clone(); 5]}),
            json!({"file":LETTER,"edits":[]}),
        ] {
            assert!(proposal::candidate(PATTERNS, "", &invalid.to_string(), "german").is_err());
        }
        for to in [
            "Missing {}.",
            "{} {}\"; unsafe {}",
            "{} {}\n#[ignore]",
            "{} {} include_str!()",
        ] {
            let mut bad = edit.clone();
            bad["to"] = json!(to);
            let response = json!({"file":LETTER,"edits":[bad]}).to_string();
            assert!(proposal::candidate(PATTERNS, "", &response, "german").is_err());
        }
        assert!(proposal::candidate(PATTERNS, "", &"x".repeat(4097), "german").is_err());
    }

    #[test]
    fn zero_filtered_ignored_or_failed_tests_cannot_pass_verification() {
        let mut output = String::new();
        assert!(check_tests(true, &output, "regression").is_err());
        for id in SCORECARD {
            output.push_str(&format!(
                "test documents::scorecard::scorecard_{id} ... ok\r\n"
            ));
        }
        assert!(check_tests(true, &output, "regression").is_err());
        output.push_str("test regression ... ok\r\n");
        assert!(check_tests(true, &output, "regression").is_ok());
        assert!(check_tests(false, &output, "regression").is_err());
        assert!(check_tests(
            true,
            &output.replacen("... ok", "... ignored", 1),
            "regression"
        )
        .is_err());
    }

    #[test]
    fn non_checkout_fails_closed_and_staged_build_never_replaces_running_binary() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        assert_eq!(validate(root).unwrap_err(), INVALID);
        let running = root.join(TARGET).join("release").join(EXE);
        fs::create_dir_all(running.parent().unwrap()).unwrap();
        fs::write(&running, "running").unwrap();
        let cwd = root.join("detached");
        let rebuilt = cwd.join(TARGET).join("release").join(EXE);
        fs::create_dir_all(rebuilt.parent().unwrap()).unwrap();
        fs::write(rebuilt, "rebuilt").unwrap();
        let output = stage(root, &cwd).unwrap();
        let binary = output.path().join(EXE);
        assert_eq!(fs::read_to_string(&binary).unwrap(), "rebuilt");
        drop(output);
        assert!(!binary.exists());
        assert_eq!(fs::read_to_string(running).unwrap(), "running");
    }
}
