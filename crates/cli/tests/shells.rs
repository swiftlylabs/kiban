use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::{Command as Process, ExitCode};

use kiban_cli::{App, Command, Flag, Invocation, choices, flags};

choices! {
    enum Format {
        Text = "text",
        Json = "json",
    }
}

flags! {
    struct Migrate {
        format: Format = Flag::new(Format::Text).choices(Format::CHOICES),
        dry_run: bool = Flag::switch(),
        dsn: Option<String> = Flag::optional(),
        steps: u32 = Flag::new(1),
    }
}

fn app() -> App {
    let migrate = Command::new("migrate")
        .summary("Apply migrations")
        .args("[table]", ..=1)
        .complete_args(|_, _| {
            ["users", "orders", "order items"]
                .map(String::from)
                .to_vec()
        })
        .run(|_: &mut Invocation, _: Migrate| Ok(()));
    App::new(
        Command::new("myapp")
            .command(Command::new("db").command(migrate))
            .command(Command::new("greet").run(|_, ()| Ok(()))),
    )
}

fn find(names: &[&str]) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    names.iter().find_map(|name| {
        env::split_paths(&path)
            .map(|dir| dir.join(format!("{name}{}", env::consts::EXE_SUFFIX)))
            // System32\bash.exe starts WSL, which cannot run this binary.
            .find(|file| {
                file.is_file()
                    && !file
                        .to_string_lossy()
                        .to_lowercase()
                        .contains("system32\\bash")
            })
    })
}

fn output(process: &mut Process) -> Vec<String> {
    let result = process.output().unwrap();
    let errors = String::from_utf8_lossy(&result.stderr);
    assert!(result.status.success(), "{:?}: {errors}", result.status);
    String::from_utf8_lossy(&result.stdout)
        .lines()
        .map(str::to_owned)
        .collect()
}

fn check(line: &str, mut got: Vec<String>, want: &[&str]) {
    let mut want = want.to_vec();
    got.sort();
    want.sort();
    assert_eq!(got, want, "{line:?}");
}

fn bash(program: PathBuf, script: &str) {
    const HARNESS: &str = r#"
COMP_LINE=$1
COMP_POINT=${#COMP_LINE}
_myapp_complete myapp
(( ${#COMPREPLY[@]} )) && printf '%s\n' "${COMPREPLY[@]}"
true
"#;
    let cases: &[(&str, &[&str])] = &[
        ("myapp ", &["db", "greet", "help", "completion"]),
        ("myapp d", &["db"]),
        ("myapp db ", &["migrate"]),
        ("myapp db migrate ", &["users", "orders", r"order\ items"]),
        ("myapp db migrate --d", &["--dry-run", "--dsn"]),
        ("myapp db migrate --format ", &["text", "json"]),
        ("myapp db migrate --format=", &["text", "json"]),
        ("myapp db migrate --format=j", &["json"]),
        ("myapp db migrate --steps ", &[]),
    ];
    for (line, want) in cases {
        let got = output(Process::new(&program).args([
            "--norc",
            "-c",
            &format!("{script}{HARNESS}"),
            "bash",
            line,
        ]));
        check(line, got, want);
    }
}

fn powershell(program: PathBuf, script: &str, dir: &std::path::Path) {
    let file = dir.join("complete.ps1");
    fs::write(&file, script).unwrap();
    let cases: &[(&str, &[&str])] = &[
        ("myapp ", &["db", "greet", "help", "completion"]),
        ("myapp d", &["db"]),
        ("myapp db ", &["migrate"]),
        ("myapp db migrate ", &["users", "orders", "'order items'"]),
        ("myapp db migrate --d", &["--dry-run", "--dsn"]),
        ("myapp db migrate --format ", &["text", "json"]),
        (
            "myapp db migrate --format=",
            &["--format=text", "--format=json"],
        ),
        ("myapp db migrate --format j", &["json"]),
    ];
    // One run for all lines, because PowerShell starts slowly.
    let mut command = format!(
        "Get-Content -Raw -LiteralPath '{}' | Invoke-Expression\n",
        file.display()
    );
    for (line, _) in cases {
        command += &format!(
            "(TabExpansion2 -inputScript '{line}' -cursorColumn {}).CompletionMatches.CompletionText -join '|'\nWrite-Output '#'\n",
            line.len()
        );
    }
    let out =
        output(Process::new(program).args(["-NoProfile", "-NonInteractive", "-Command", &command]))
            .join("\n");
    let blocks: Vec<&str> = out.split('#').collect();
    assert!(blocks.len() > cases.len(), "{out:?}");
    for ((line, want), block) in cases.iter().zip(blocks) {
        let got = block
            .trim()
            .split('|')
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .collect();
        check(line, got, want);
    }
}

fn zsh(program: PathBuf, script: &str) {
    // Stands in for the completion system, which only runs in an interactive shell.
    const STUBS: &str = "compdef() { }\n_describe() { print -rl -- \"${(@P)2}\" }\n_files() { }\n";
    const HARNESS: &str = "\nwords=(\"${(@s: :)1}\")\nCURRENT=${#words}\n_myapp\n";
    let cases: &[(&str, &[&str])] = &[
        ("myapp db ", &["migrate:Apply migrations"]),
        ("myapp db migrate --format ", &["text:", "json:"]),
    ];
    for (line, want) in cases {
        let got = output(Process::new(&program).args([
            "-f",
            "-c",
            &format!("{STUBS}{script}{HARNESS}"),
            "zsh",
            line,
        ]));
        check(line, got, want);
    }
}

fn fish(program: PathBuf, script: &str) {
    let cases: &[(&str, &[&str])] = &[
        ("myapp db ", &["migrate\tApply migrations"]),
        ("myapp db migrate --format ", &["text", "json"]),
    ];
    for (line, want) in cases {
        let got = output(Process::new(&program).args([
            "--no-config",
            "-c",
            &format!("{script}\ncomplete -C '{line}'"),
        ]));
        check(line, got, want);
    }
}

// This binary is also the app being completed: each shell runs a copy of it named myapp.
fn main() -> ExitCode {
    if env::var_os("CLI_TEST_APP").is_some() {
        return app().main();
    }
    let dir = env::temp_dir().join(format!("kiban-cli-shells-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    fs::copy(
        env::current_exe().unwrap(),
        dir.join(format!("myapp{}", env::consts::EXE_SUFFIX)),
    )
    .unwrap();
    let path = env::var_os("PATH").unwrap_or_default();
    let paths = std::iter::once(dir.clone()).chain(env::split_paths(&path));
    // SAFETY: nothing else runs yet, as this test has no harness and no threads.
    unsafe {
        env::set_var("PATH", env::join_paths(paths).unwrap());
        env::set_var("CLI_TEST_APP", "1");
    }

    let script = |shell| app().completion_script(shell).unwrap();
    for (shell, names) in [
        ("bash", &["bash"][..]),
        ("powershell", &["pwsh", "powershell"]),
        ("zsh", &["zsh"]),
        ("fish", &["fish"]),
    ] {
        let Some(program) = find(names) else {
            println!("test {shell} ... skipped, not installed");
            continue;
        };
        match shell {
            "bash" => bash(program, &script(shell)),
            "powershell" => powershell(program, &script(shell), &dir),
            "zsh" => zsh(program, &script(shell)),
            _ => fish(program, &script(shell)),
        }
        println!("test {shell} ... ok");
    }
    fs::remove_dir_all(&dir).unwrap();
    ExitCode::SUCCESS
}
