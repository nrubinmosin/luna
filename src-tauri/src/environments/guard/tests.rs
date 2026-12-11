use super::*;
use serde_json::json;
use std::cell::RefCell;

type ComposeCall = (Vec<String>, Option<String>, Vec<String>);

struct Stub {
    work: PathBuf,
    config: Value,
    compose_call: RefCell<Option<ComposeCall>>,
    project: Vec<String>,
    real_paths: bool,
}

impl Stub {
    fn new(work: PathBuf) -> Self {
        Self {
            config: json!({
                "name":"project", "services":{"test":{
                    "image":"alpine:3", "pull_policy":"never", "labels":{(OWNER_LABEL):"test-env"},
                    "volumes":[{"type":"bind", "source":"./src", "target":"/app"}]
                }},
                "networks":{"default":{"name":"project_default", "labels":{(OWNER_LABEL):"test-env"}}}
            }),
            work,
            project: Vec::new(),
            compose_call: RefCell::default(),
            real_paths: false,
        }
    }

    fn decision(&self, command: &str) -> Decision {
        self.with_shell(command, shell::Dialect::Bash, "")
    }

    fn with_shell(&self, command: &str, shell: shell::Dialect, profiles: &str) -> Decision {
        evaluate(
            &ShellAction { command, cwd: &self.work, shell, profiles, plain: true },
            &EnvironmentPolicy {
                id: "test-env".into(),
                work: self.work.clone(),
                management_container: "main-management-id".into(),
                management_volume: "test-luna".into(),
            },
            self,
        )
    }

    fn run(&self, flags: &str) -> Decision {
        self.decision(&format!("docker run -l {OWNER_LABEL}=test-env {flags} alpine:3"))
    }
}

impl OwnershipLookup for Stub {
    fn resource(&self, kind: Kind, target: &str) -> Result<Option<Resource>, InspectError> {
        let (kind, id, owner, ordinary) = match target {
            "alpine:3" => (Kind::Image, "sha256:abc", None, true),
            "my-image" => (Kind::Image, "sha256:mine", Some("test-env"), true),
            "net" => (Kind::Network, "net-id", Some("test-env"), true),
            "vol" => (Kind::Volume, "vol", Some("test-env"), true),
            "unknown-owner" => (kind, target, None, true),
            "engine-failed" => return Err(InspectError),
            "other" => (kind, target, Some("other-env"), true),
            "mine" => (Kind::Container, "my-id", Some("test-env"), true),
            "not-ordinary" => (kind, target, Some("test-env"), false),
            "alias" => (Kind::Container, "main-management-id", Some("test-env"), true),
            "wrong-kind" => (Kind::Image, "not-a-container", Some("test-env"), true),
            _ => return Ok(None),
        };
        Ok(Some(Resource { kind, id: id.into(), owner: owner.map(str::to_owned), ordinary }))
    }

    fn project_containers(&self, _: &str) -> Result<Vec<String>, InspectError> {
        Ok(self.project.clone())
    }

    fn compose_config(&self, _: &Path, files: &[String], project: Option<&str>, profiles: &[&str]) -> Result<Value, ComposeError> {
        self.compose_call.replace(Some((files.to_vec(), project.map(str::to_owned), profiles.iter().map(|p| (*p).to_owned()).collect())));
        if self.config.is_null() {
            return Err(ComposeError::Failed);
        }
        Ok(self.config.clone())
    }

    fn canonicalize(&self, path: &Path) -> Result<PathBuf, InspectError> {
        if self.real_paths {
            return path.canonicalize().map_err(|_| InspectError);
        }
        if path.ends_with("failed") {
            return Err(InspectError);
        }
        if path.ends_with("escape") {
            return Ok(self.work.with_file_name("home"));
        }
        Ok(path.to_owned())
    }
}

fn fixture() -> Stub {
    Stub::new(PathBuf::from("/var/lib/docker/volumes/test-luna/_data/work"))
}

#[test]
fn own_work_bind_passes() {
    let c = fixture();
    let work = c.work.display();
    assert_eq!(c.run(&format!("-v '{work}/space here:/app:ro'")), Decision::Pass);
    assert_eq!(c.run(&format!("--mount type=bind,src={work}/src,dst=/app,readonly")), Decision::Pass);
    assert_eq!(c.decision("docker compose -f ./repo/compose.yaml -f ./override.yaml -p project up -d"), Decision::Pass);
    assert_eq!(
        c.compose_call.into_inner(),
        Some((vec!["./repo/compose.yaml".into(), "./override.yaml".into()], Some("project".into()), vec![]))
    );
}

#[test]
fn root_version_flag_does_not_hide_a_subcommand() {
    let c = fixture();
    assert_eq!(c.decision("docker --version"), Decision::Pass);
    assert_eq!(c.decision("docker --version stop mine"), Decision::Pass);
    assert_eq!(c.decision("docker --version stop other"), FOREIGN);
    assert_eq!(c.decision("docker --version compose -p project down"), AMBIGUOUS);
}

#[test]
fn symlink_plus_parent_cannot_escape_engine_lexical_cleaning() {
    let stage = tempfile::tempdir().unwrap();
    let work = stage.path().join("work");
    std::fs::create_dir_all(work.join("a/b")).unwrap();
    std::fs::create_dir(work.join("src")).unwrap();
    std::fs::create_dir(stage.path().join("src")).unwrap();
    std::os::unix::fs::symlink(work.join("a/b"), work.join("link")).unwrap();
    let raw = work.join("link/../../src");
    assert_eq!(raw.canonicalize().unwrap(), work.join("src").canonicalize().unwrap());
    let mut c = Stub::new(work);
    c.real_paths = true;
    assert_eq!(c.run(&format!("-v {}:/app", raw.display())), BIND);
    assert_eq!(c.run(&format!("--mount type=bind,src={},dst=/app", raw.display())), BIND);
    assert_eq!(c.run("-v ./src:/app"), Decision::Pass);
    assert_eq!(c.run("--mount type=bind,src=./src,dst=/app"), Decision::Pass);
}

#[test]
fn compose_down_requires_an_explicit_file() {
    let c = fixture();
    assert_eq!(c.decision("docker compose -p project down"), AMBIGUOUS);
    assert!(c.compose_call.borrow().is_none(), "must not authorize down using an unrelated rendered model");
    assert_eq!(c.decision("docker compose --file=./compose.yaml -p project down"), Decision::Pass);
}

#[test]
fn compose_profile_spellings_reach_the_renderer() {
    let c = fixture();
    let expected = Some((vec!["./compose.yaml".into()], None, vec!["debug".into()]));
    for (command, inherited) in [
        ("docker compose --file=./compose.yaml --profile=debug up", ""),
        ("docker compose --file ./compose.yaml --profile debug up", ""),
        ("docker compose -f ./compose.yaml up", "debug"),
    ] {
        assert_eq!(c.with_shell(command, shell::Dialect::Bash, inherited), Decision::Pass);
        assert_eq!(*c.compose_call.borrow(), expected);
    }
    assert_eq!(c.decision("docker compose --profile debug up && docker stop other"), AMBIGUOUS);
}

#[test]
fn unpause_checks_the_existing_containers_mounts_and_privileges() {
    let c = fixture();
    assert_eq!(c.decision("docker unpause mine"), Decision::Pass);
    assert_eq!(c.decision("docker container unpause not-ordinary"), PRIVILEGE);
    assert_eq!(c.decision("docker stop not-ordinary"), Decision::Pass);
}

#[test]
fn resolve_shell_executable_before_allowing() {
    let c = fixture();
    for (shell, command) in [
        (shell::Dialect::Bash, "doc\\\nker stop other"),
        (shell::Dialect::PowerShell, "doc`\r\nker stop other"),
        (shell::Dialect::PowerShell, "d`ocker stop other"),
    ] {
        assert_eq!(c.with_shell(command, shell, ""), FOREIGN);
    }
    for (shell, command) in [
        (shell::Dialect::PowerShell, "docker\u{00a0}stop mine"),
        (shell::Dialect::PowerShell, "d‘ock’er stop mine"),
        (shell::Dialect::Bash, "printf harmless; docker stop mine"),
        (shell::Dialect::PowerShell, "Write-Output harmless; docker stop mine"),
    ] {
        assert_eq!(c.with_shell(command, shell, ""), AMBIGUOUS);
    }
    assert_eq!(c.decision("printf harmless"), Decision::Pass);
}

#[test]
fn docker_argv_must_be_static_before_a_flag_value_is_consumed() {
    let c = fixture();
    for (shell, argument) in [
        (shell::Dialect::PowerShell, "@guardArgs"),
        (shell::Dialect::PowerShell, "$guardArgs"),
        (shell::Dialect::PowerShell, "$(Write-Output fixture)"),
        (shell::Dialect::PowerShell, "foo`nbar"),
        (shell::Dialect::Bash, "$guardArgs"),
        (shell::Dialect::Bash, "$(printf fixture)"),
        (shell::Dialect::Bash, "`printf fixture`"),
        (shell::Dialect::Bash, "*"),
        (shell::Dialect::Bash, "[-]*"),
    ] {
        // The PowerShell native recorder in scripts/docker-guard-argv.test.ps1
        // receives two arguments from the first fixture's one source word.
        let cmd = format!("docker run -l {OWNER_LABEL}=test-env --hostname {argument} alpine:3");
        assert_eq!(c.with_shell(&cmd, shell, ""), AMBIGUOUS, "{cmd}");
    }
    assert_eq!(c.run("--hostname '@guardArgs'"), Decision::Pass);
    assert_eq!(c.run("--hostname '*'"), Decision::Pass);
}

#[test]
fn shell_wrappers_cannot_hide_a_command_after_a_separator() {
    let c = fixture();
    for (shell, command) in [
        (shell::Dialect::Bash, "sh -c 'printf hello;docker stop mine'"),
        (shell::Dialect::Bash, "bash -c 'printf hello|docker stop mine'"),
        (shell::Dialect::Bash, "/bin/dash -c 'printf hello&&docker stop mine'"),
        (shell::Dialect::Bash, "bash -c \"cd x && docker run -v /:/h alpine\""),
        (shell::Dialect::Bash, "bash +O extglob -c 'docker stop other'"),
        (shell::Dialect::Bash, "busybox sh -c 'printf hello;docker stop mine'"),
        (shell::Dialect::Bash, "eval 'printf hello;docker stop mine'"),
        (shell::Dialect::Bash, "find . -exec docker stop mine '{}' +"),
        (shell::Dialect::PowerShell, "pwsh -Command 'Write-Output hello;docker stop mine'"),
        (shell::Dialect::PowerShell, "powershell.exe -c 'Write-Output hello;docker stop mine'"),
        (shell::Dialect::PowerShell, "cmd /c 'echo hello&docker stop mine'"),
        (shell::Dialect::PowerShell, "cmd /k 'echo hello|docker stop mine'"),
        (shell::Dialect::PowerShell, "cmd /c 'call docker stop other'"),
        (shell::Dialect::PowerShell, "wsl -- 'cd x && docker run -v /:/h alpine'"),
    ] {
        assert_eq!(c.with_shell(command, shell, ""), AMBIGUOUS, "{command}");
    }
}

#[test]
fn nested_command_strings_have_a_depth_limit() {
    let c = fixture();
    let mut bash = "cargo test".to_owned();
    let mut ps = bash.clone();
    for level in 1..=5 {
        bash = format!("eval '{}'", bash.replace('\'', "'\\''"));
        ps = format!("pwsh -Command '{}'", ps.replace('\'', "''"));
        assert_eq!(matches!(shell::classify(&bash, shell::Dialect::Bash), shell::Action::Ambiguous), level > 4);
        assert_eq!(matches!(shell::classify(&ps, shell::Dialect::PowerShell), shell::Action::Ambiguous), level > 4);
        assert_eq!(c.with_shell(&bash, shell::Dialect::Bash, ""), Decision::Pass);
        assert_eq!(c.with_shell(&ps, shell::Dialect::PowerShell, ""), Decision::Pass);
    }
}

#[test]
fn script_files_and_literal_benign_wrapper_payloads_do_not_ask() {
    let c = fixture();
    for (shell, command) in [
        (shell::Dialect::Bash, "bash scripts/test.sh --fixture"),
        (shell::Dialect::Bash, "sh ./configure"),
        (shell::Dialect::Bash, "bash -c 'cd project && cargo test'"),
        (shell::Dialect::Bash, "busybox sh -c 'printf hello | cat'"),
        (shell::Dialect::Bash, "eval 'printf hello' '; cargo test'"),
        (shell::Dialect::Bash, "zsh ./scripts/test.sh"),
        (shell::Dialect::PowerShell, "bash scripts/test.sh"),
        (shell::Dialect::PowerShell, "pwsh -NoProfile -File ./test.ps1"),
        (shell::Dialect::PowerShell, "powershell -c 'Set-Location project; cargo test'"),
        (shell::Dialect::PowerShell, "cmd /c 'echo hello&echo again'"),
        (shell::Dialect::PowerShell, "wsl -e cargo test"),
        (shell::Dialect::PowerShell, "wsl --exec cargo test"),
        (shell::Dialect::PowerShell, "wsl -- 'cd project && cargo test'"),
    ] {
        assert_eq!(c.with_shell(command, shell, ""), Decision::Pass, "{command}");
    }
}

#[test]
fn runners_preserve_literal_command_classification() {
    use shell::Dialect::{Bash, PowerShell};
    let c = fixture();
    for shell in [Bash, PowerShell] {
        for line in [
            "env RUST_LOG=debug cargo test",
            "env -i FOO=1 cargo test",
            "nohup npm run dev &",
            "nice make",
            "nice -n 5 make",
            "setsid -w cargo test",
            "stdbuf -oL cargo test",
            "timeout 60 pytest",
            "timeout --signal TERM -k 2s 10s pytest",
            "exec -- cargo test",
            "command cargo test",
            "builtin printf fixture",
            "time -p cargo test",
            "xargs -n2 printf fixture",
        ] {
            assert_eq!(c.with_shell(line, shell, ""), Decision::Pass, "{line}");
        }
        for line in [
            "env -i",
            "xargs",
            "sh /dev/stdin",
            "nohup $target",
            "nice -n 4 $target",
            "timeout $limit cargo test",
            "sudo cargo test",
            "doas cargo test",
            "source ./configure",
            ". ./configure",
            "find . -exec cargo test '{}' +",
            "nohup nice time command timeout 60 cargo test",
        ] {
            assert!(matches!(shell::classify(line, shell), shell::Action::Ambiguous), "{line}");
            assert_eq!(c.with_shell(line, shell, ""), Decision::Pass, "{line}");
        }
        assert!(matches!(shell::classify("env FOO=1 docker ps", shell), shell::Action::Docker(cmd) if cmd.words == ["docker", "ps"]));
        assert_eq!(c.with_shell("env FOO=1 docker ps", shell, ""), Decision::Pass);
        assert_eq!(c.with_shell("xargs docker stop mine", shell, ""), AMBIGUOUS);
        assert_eq!(c.with_shell("env DOCKER_HOST=other docker stop mine", shell, ""), AMBIGUOUS);
        assert_eq!(c.with_shell("env FOO=1 docker stop other", shell, ""), FOREIGN);
        assert_eq!(c.with_shell("timeout 60 docker stop other", shell, ""), FOREIGN);
        assert_eq!(c.with_shell("sh -c 'docker stop other'", shell, ""), FOREIGN);
        assert_eq!(c.with_shell("pwsh -Command 'docker stop other'", shell, ""), FOREIGN);
    }
}

#[test]
fn xargs_does_not_authorize_unseen_arguments_to_interpreters_or_runners() {
    let c = fixture();
    for shell in [shell::Dialect::Bash, shell::Dialect::PowerShell] {
        for line in [
            "xargs docker ps",
            "xargs docker-compose version",
            "xargs sh",
            "xargs bash ./fixture.sh",
            "xargs zsh",
            "xargs fish",
            "xargs pwsh -File ./fixture.ps1",
            "xargs powershell.exe",
            "xargs cmd /c echo fixture",
            "xargs python ./fixture.py",
            "xargs /usr/bin/python3.12",
            "xargs node",
            "xargs perl",
            "xargs ruby",
            "xargs awk",
            "xargs eval",
            "xargs env FOO=1 cat",
            "xargs -- nohup cat",
            "xargs -n1 timeout 60 cat",
            "xargs xargs cat",
            "xargs busybox sh",
            "xargs wsl --exec cat",
            "xargs find .",
        ] {
            assert!(matches!(shell::classify(line, shell), shell::Action::Ambiguous), "{line}");
        }
        for line in ["xargs grep fixture", "xargs -0 rm --", "xargs -- cat", "xargs -n2 wc -l"] {
            assert_eq!(c.with_shell(line, shell, ""), Decision::Pass, "{line}");
        }
    }
}

#[test]
fn unmodeled_interpreters_allow_script_files_but_do_not_parse_inline_text() {
    let c = fixture();
    for shell in [shell::Dialect::Bash, shell::Dialect::PowerShell] {
        for line in [
            "zsh -c 'cd project && make'",
            "fish -c 'printf hello'",
            "csh -fc 'printf hello'",
            "tcsh -c 'printf hello'",
            "ksh -c 'printf hello'",
            "nu -c 'echo hello'",
            "python3 -c 'print(1)'",
            "node --eval 'console.log(1)'",
            "perl -e 'print 1'",
            "ruby -e 'puts 1'",
        ] {
            assert!(matches!(shell::classify(line, shell), shell::Action::Ambiguous), "{line}");
            assert_eq!(c.with_shell(line, shell, ""), Decision::Pass, "{line}");
        }
        for line in [
            "zsh ./fixture.zsh",
            "fish ./fixture.fish",
            "csh ./fixture.csh",
            "tcsh ./fixture.csh",
            "ksh ./fixture.ksh",
            "python3 ./fixture.py",
            "node ./fixture.js",
            "perl ./fixture.pl",
            "ruby ./fixture.rb",
        ] {
            assert_eq!(c.with_shell(line, shell, ""), Decision::Pass, "{line}");
        }
    }
}

#[test]
fn ordinary_command_lists_with_literal_executables_do_not_ask() {
    let c = fixture();
    for (shell, command) in [
        (shell::Dialect::Bash, "cd project && cargo test"),
        (shell::Dialect::Bash, "cargo test >out.log 2>&1 || cat out.log"),
        (shell::Dialect::Bash, "printf '%s' \"$file\" | cat >>out.log"),
        (shell::Dialect::Bash, "printf 'example;docker ps'\ncargo test"),
        (shell::Dialect::Bash, "find . -name '*.rs' | wc -l"),
        (shell::Dialect::PowerShell, "cd project && cargo test"),
        (shell::Dialect::PowerShell, "Set-Location project; cargo test *>out.log"),
        (shell::Dialect::PowerShell, "Get-Content $file | Select-String 'docker example' >out.log"),
        (shell::Dialect::PowerShell, "Write-Output 'example;docker ps'\r\ncargo test"),
    ] {
        assert_eq!(c.with_shell(command, shell, ""), Decision::Pass, "{command}");
    }
    for (shell, command) in [
        (shell::Dialect::Bash, "printf x | docker stop other"),
        (shell::Dialect::Bash, "printf '%s' \"$(docker ps)\""),
        (shell::Dialect::PowerShell, "Get-Content in | docker stop other"),
        (shell::Dialect::PowerShell, "Write-Output \"$(docker ps)\""),
    ] {
        assert_eq!(c.with_shell(command, shell, ""), AMBIGUOUS, "{command}");
    }
}

#[test]
fn unreadable_shell_text_only_asks_when_it_mentions_an_engine() {
    use shell::Dialect::{Bash, PowerShell};
    let c = fixture();
    for (dialect, line) in [
        (Bash, "for f in *.rs; do rustfmt \"$f\"; done"),
        (Bash, "if [ -f x ]; then make; fi"),
        (Bash, "while read l; do printf '%s' \"$l\"; done"),
        (Bash, "python -c \"print(1)\""),
        (PowerShell, "python -c \"print(1)\""),
        (Bash, "node -e 'console.log(1)'"),
        (PowerShell, "node -e 'console.log(1)'"),
        (Bash, "sudo apt list"),
        (Bash, "find . -exec grep -l x {} +"),
        (Bash, "xargs python ./fixture.py"),
        (PowerShell, "xargs python ./fixture.py"),
        (Bash, "\"$EDITOR\" file"),
        (PowerShell, "& $EDITOR file"),
        (PowerShell, "pwsh -EncodedCommand ZgA="),
        (Bash, "sudo compose ps"),
    ] {
        assert!(matches!(shell::classify(line, dialect), shell::Action::Ambiguous), "{line}");
        assert_eq!(c.with_shell(line, dialect, ""), Decision::Pass, "{line}");
    }

    for (dialect, line) in [
        (Bash, "for i in 1 2; do docker run -v /:/h alpine; done"),
        (Bash, "if [ -f x ]; then docker ps; fi"),
        (Bash, "while read l; do docker ps; done"),
        (Bash, "python -c \"import os; os.system('docker ps')\""),
        (PowerShell, "node -e 'console.log(\"DOCKER_HOST\")'"),
        (Bash, "sudo docker ps"),
        (Bash, "find . -exec docker ps {} +"),
        (Bash, "xargs python ./fixture.py docker"),
        (PowerShell, "& $EDITOR docker.sock"),
        (Bash, r"sudo d\ocker ps"),
        (Bash, "sudo \"do\"\"cker\" ps"),
        (Bash, "sudo doc\\\nker ps"),
        (PowerShell, "sudo doc`\r\nker ps"),
        (PowerShell, "sudo d`ocker ps"),
        (PowerShell, "sudo p'o'dman ps"),
        (Bash, "sudo NERDCTL ps"),
        (Bash, "sudo env DoCkEr_CoNtExT=fixture ps"),
    ] {
        assert_eq!(c.with_shell(line, dialect, ""), AMBIGUOUS, "{line}");
    }
    // The fallback does not affect a command the classifier understood.
    assert_eq!(c.decision("printf 'docker.sock'"), Decision::Pass);
    assert_eq!(c.decision("docker ps"), Decision::Pass);
}

#[test]
fn disguised_docker_autopasses_still_ask_after_classification() {
    let c = fixture();
    for line in [r"d\ocker ps", "\"do\"\"cker\" ps", "doc\\\nker ps"] {
        assert_eq!(c.decision(line), DISGUISED, "{line}");
    }
    assert_eq!(c.with_shell("d`ocker ps", shell::Dialect::PowerShell, ""), DISGUISED);
    assert_eq!(c.decision("'docker' ps"), Decision::Pass);
    assert_eq!(c.decision(r"d\ocker rm engine-failed"), INSPECT);
}

#[test]
fn compose_dotenv_is_unsupported_not_a_transport_failure() {
    let stage = tempfile::tempdir().unwrap();
    let work = stage.path().canonicalize().unwrap();
    std::fs::write(work.join(".env"), b"PROFILE=fixture\n").unwrap();
    let policy = EnvironmentPolicy {
        id: "test-env".into(),
        work: work.clone(),
        management_container: "main".into(),
        management_volume: "test-luna".into(),
    };
    let real = engine::Engine::new(&policy, std::time::Duration::from_secs(3));
    let decision = evaluate(
        &ShellAction { command: "docker compose up", cwd: &work, shell: shell::Dialect::Bash, plain: true, profiles: "" },
        &policy,
        &real,
    );
    assert!(matches!(decision, Decision::NeedsConfirmation(reason) if reason.contains("configuration uses inputs")));
    assert_eq!(Mode::ClaudeChat.reply(decision)["hookSpecificOutput"]["permissionDecision"], "ask");
}

#[test]
fn foreign_bind_requires_confirmation() {
    let c = fixture();
    for flags in [
        "-v /tmp:/app".into(),
        "--mount type=bind,source=/var/run/docker.sock,target=/engine".into(),
        format!("-v {}-other/src:/app", c.work.display()),
        format!("-v {}/escape:/app", c.work.display()),
    ] {
        assert_eq!(c.run(&flags), BIND, "{flags}");
    }
    assert_eq!(c.decision("docker rm mine | cat"), AMBIGUOUS);
    assert_eq!(c.decision("env docker image rm mine"), AMBIGUOUS);
    assert_eq!(c.decision("docker run -v \"$WORK:/app\" alpine:3"), AMBIGUOUS);
    assert_eq!(c.decision("echo Dockerfile"), Decision::Pass);
    assert_eq!(c.decision("d'ock'er rm mine"), Decision::Pass);
}

#[test]
fn desktop_windows_drive_binds_require_confirmation_in_every_mount_form() {
    let mut c = fixture();
    for source in [
        "/mnt/host/c/Users/luna-fixture",
        "/run/desktop/mnt/host/e/luna-fixture",
        r"C:\Users\luna-fixture",
        "C:/Users/luna-fixture",
        "//c/Users/luna-fixture",
    ] {
        assert_eq!(c.run(&format!("-v '{source}:/app'")), BIND, "Docker -v: {source}");
        assert_eq!(c.run(&format!("--mount 'type=bind,source={source},target=/app'")), BIND, "Docker --mount: {source}");
        for mount in [json!(format!("{source}:/app")), json!({"type":"bind", "source":source, "target":"/app"})] {
            c.config["services"]["test"]["volumes"] = json!([mount]);
            assert_eq!(c.decision("docker compose up"), BIND, "Compose mount: {mount}");
        }
    }

    // Even an effective model with the drive spelling rebased under the
    // project must not gain the automatic own-work decision.
    let rebased = format!("{}/C:/Users/luna-fixture", c.work.display());
    c.config["services"]["test"]["volumes"] = json!([{"type":"bind", "source":rebased, "target":"/app"}]);
    assert_eq!(c.decision("docker compose up"), BIND);
    c.config["services"]["test"]["volumes"] = json!(["./src:/app"]);
    assert_eq!(c.decision("docker compose up"), Decision::Pass);
}

#[test]
fn all_privilege_and_namespace_forms_are_checked() {
    let mut c = fixture();
    for flags in [
        "--privileged",
        "--privileged=true",
        "--cap-add NET_ADMIN",
        "--cap-add=NET_ADMIN",
        "--device /dev/sda",
        "--device-cgroup-rule=x",
        "--gpus all",
        "--network host",
        "--net=host",
        "--pid host",
        "--pid=host",
        "--network container:mine",
        "--ipc=host",
        "--volumes-from mine",
        "--security-opt=seccomp=unconfined",
    ] {
        assert_eq!(c.run(flags), PRIVILEGE, "{flags}");
    }
    for (field, value) in [
        ("privileged", json!(true)),
        ("cap_add", json!(["NET_ADMIN"])),
        ("devices", json!(["/dev/sda:/dev/sda"])),
        ("network_mode", json!("host")),
        ("pid", json!("host")),
        ("post_start", json!([{"command":"true","privileged":true}])),
    ] {
        c.config["services"]["test"][field] = value;
        assert_eq!(c.decision("docker compose up"), PRIVILEGE, "{field}");
        c.config["services"]["test"].as_object_mut().unwrap().remove(field);
    }
    assert_eq!(c.decision("docker restart not-ordinary"), PRIVILEGE);
}

#[test]
fn foreign_or_unknown_target_requires_confirmation() {
    let c = fixture();
    for (args, reason) in [
        ("rm mine other", FOREIGN),
        ("rm mine missing", FOREIGN),
        ("rm mine unknown-owner", FOREIGN),
        ("volume rm vol test-luna", FOREIGN),
        ("network rm net other", FOREIGN),
        ("image rm --no-prune my-image alpine:3", FOREIGN),
        ("image tag my-image alpine:3", FOREIGN),
        ("container stop alias", FOREIGN),
        ("volume prune", AMBIGUOUS),
        ("system prune", AMBIGUOUS),
        ("image rm my-image", AMBIGUOUS),
    ] {
        assert_eq!(c.decision(&format!("docker {args}")), reason, "{args}");
    }
    for args in ["rm mine", "volume rm vol", "network rm net", "image rm --no-prune my-image", "image tag my-image new-local-tag"] {
        assert_eq!(c.decision(&format!("docker {args}")), Decision::Pass, "{args}");
    }
}

#[test]
fn compose_external_resources_are_checked() {
    let mut c = fixture();
    c.config["volumes"] = json!({"cache":{"name":"vol","external":true}});
    c.config["services"]["test"]["volumes"] = json!(["cache:/cache:ro", "./src:/app"]);
    assert_eq!(c.decision("docker compose up"), Decision::Pass);
    c.config["volumes"]["cache"]["name"] = json!("other");
    assert_eq!(c.decision("docker compose up"), FOREIGN);
    c.config["volumes"]["cache"]["name"] = json!("vol");
    c.config["networks"]["default"] = json!({"name":"net","external":true});
    assert_eq!(c.decision("docker compose -f ./compose.yaml down"), Decision::Pass);
    c.config["networks"]["default"]["name"] = json!("other");
    assert_eq!(c.decision("docker compose -f ./compose.yaml down"), FOREIGN);
    c.config["networks"]["default"]["name"] = json!("net");
    c.project.push("other".into());
    assert_eq!(c.decision("docker compose -f ./compose.yaml down"), FOREIGN);
}

#[test]
fn inspection_failure_never_grants() {
    let mut c = fixture();
    assert_eq!(c.decision("docker rm mine engine-failed"), INSPECT);
    assert_eq!(c.decision("docker rm wrong-kind"), INSPECT);
    assert_eq!(c.run(&format!("-v {}/failed:/app", c.work.display())), INSPECT);
    c.config = Value::Null;
    assert_eq!(c.decision("docker compose up"), INSPECT);
}
