use std::collections::BTreeMap;
use std::env;

const VALUES_THAT_ARE_COMMANDS: [&str; 22] = [
    "askpass",
    "clean",
    "cmd",
    "command",
    "defaultkeycommand",
    "diff.external",
    "difffilter",
    "driver",
    "editor",
    "fsmonitor",
    "gitproxy",
    "helper",
    "packobjectshook",
    "pager",
    "process",
    "program",
    "receivepack",
    "smudge",
    "sshcommand",
    "textconv",
    "update",
    "uploadpack",
];
const SET_BY_SBX: &str = "remote.sandbox-";
const SWITCHES: [&str; 9] = ["", "true", "false", "yes", "no", "on", "off", "1", "0"];
const FILES_GIT_NAMES: [&str; 4] = ["$LOCAL", "$REMOTE", "$BASE", "$MERGED"];
const RUN_A_FILE: [&str; 13] = [
    "bash", "bun", "dash", "deno", "fish", "java", "lua", "node", "perl", "php", "ruby", "sh",
    "zsh",
];
const RUN_ANYTHING: [&str; 20] = [
    "awk", "busybox", "cargo", "doas", "env", "go", "just", "make", "nice", "nix", "nohup", "npm",
    "npx", "parallel", "pnpm", "sudo", "timeout", "uv", "xargs", "yarn",
];

pub struct Settings<'a> {
    pub is_here: &'a dyn Fn(&str) -> bool,
    pub is_on_the_path: &'a dyn Fn(&str) -> bool,
}

impl Settings<'_> {
    pub fn that_may_run_files_of_the_worktree(&self, listed: &[u8]) -> Vec<String> {
        let mut settings = BTreeMap::new();
        let listed = String::from_utf8_lossy(listed);
        let mut parts = listed.split('\0');
        while let (Some(scope), Some(setting)) = (parts.next(), parts.next()) {
            if scope != "command"
                && let Some((name, value)) = setting.split_once('\n')
            {
                let values: &mut Vec<_> = settings.entry(name).or_default();
                values.push(value);
            }
        }
        settings
            .into_iter()
            .filter(|(name, values)| values.iter().any(|value| self.may_run_a_file(name, value)))
            .map(|(name, _)| name.into())
            .collect()
    }

    fn may_run_a_file(&self, name: &str, value: &str) -> bool {
        if name == "core.hookspath" {
            return !value.is_empty() && !is_absolute(value) && !value.starts_with("%(prefix)/");
        }
        let is_a_command = name.starts_with("pager.")
            || VALUES_THAT_ARE_COMMANDS.iter().any(|command| {
                let before = name.strip_suffix(command);
                before.is_some_and(|before| before.is_empty() || before.ends_with('.'))
            });
        let after_a_mark = value.strip_prefix('!');
        if name.starts_with("alias.") || name.ends_with(".update") {
            return after_a_mark.is_some_and(|command| !self.is_plain(command));
        }
        if !is_a_command || name.starts_with(SET_BY_SBX) || SWITCHES.contains(&value) {
            return false;
        }
        let first = value.split(' ').next().unwrap_or_default();
        if name.ends_with(".helper") && after_a_mark.is_none() && !first.contains('/') {
            return false;
        }
        !self.is_plain(after_a_mark.unwrap_or(value))
    }

    fn is_plain(&self, line: &str) -> bool {
        let mut line = line.replace("$HOME/", "~/");
        for file in FILES_GIT_NAMES {
            line = line.replace(file, "/file");
        }
        if line.contains([
            '$', '`', '\\', '<', '>', '(', ')', '{', '}', '*', '?', '[', '\n',
        ]) {
            return false;
        }
        let commands = commands_in(&line).into_iter();
        let mut commands = commands.filter(|words| !words.is_empty());
        commands.all(|words| self.runs_only_what_it_names(&words))
    }

    fn runs_only_what_it_names(&self, words: &[String]) -> bool {
        let Some((program, arguments)) = words.split_first() else {
            return true;
        };
        if !is_absolute(program) && (program.contains('/') || !(self.is_on_the_path)(program)) {
            return false;
        }
        let name = program.rsplit('/').next().unwrap_or(program);
        if RUN_ANYTHING.contains(&name) {
            return false;
        }
        if name.starts_with("python") || RUN_A_FILE.contains(&name) {
            return arguments.first().is_some_and(|file| is_absolute(file));
        }
        arguments.iter().all(|argument| {
            let value = match argument.split_once('=') {
                Some((_, value)) if argument.starts_with('-') => value,
                _ => argument,
            };
            is_absolute(value)
                || argument == value && value.starts_with('-')
                || !value.contains('/') && !(self.is_here)(value)
        })
    }
}

pub fn is_on_the_path(program: &str) -> bool {
    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path).any(|inside| inside.is_absolute() && inside.join(program).is_file())
}

fn is_absolute(path: &str) -> bool {
    path.starts_with(['/', '~'])
}

fn commands_in(line: &str) -> Vec<Vec<String>> {
    let mut commands = vec![Vec::new()];
    let mut word: Option<String> = None;
    let mut quote = None;
    for letter in line.chars() {
        match letter {
            _ if quote == Some(letter) => quote = None,
            _ if quote.is_some() => word.get_or_insert_default().push(letter),
            '\'' | '"' => {
                quote = Some(letter);
                word.get_or_insert_default();
            }
            ' ' | '\t' | ';' | '|' | '&' => {
                if let (Some(word), Some(command)) = (word.take(), commands.last_mut()) {
                    command.push(word);
                }
                if !matches!(letter, ' ' | '\t') {
                    commands.push(Vec::new());
                }
            }
            _ => word.get_or_insert_default().push(letter),
        }
    }
    if let (Some(word), Some(command)) = (word, commands.last_mut()) {
        command.push(word);
    }
    commands
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON_THE_PATH: [&str; 14] = [
        "cat", "delta", "env", "gh", "git-lfs", "less", "meld", "node", "perl", "python3", "sed",
        "sh", "sops", "vim",
    ];

    fn found(settings: &[(&str, &str)]) -> Vec<String> {
        let listed: Vec<_> = settings
            .iter()
            .map(|(name, value)| format!("global\0{name}\n{value}\0"))
            .collect();
        found_in(listed.concat().as_bytes())
    }

    fn found_in(listed: &[u8]) -> Vec<String> {
        let settings = Settings {
            is_here: &|name| name == "rules",
            is_on_the_path: &|name| ON_THE_PATH.contains(&name),
        };
        settings.that_may_run_files_of_the_worktree(listed)
    }

    #[test]
    fn a_setting_is_found_unless_its_program_is_plainly_not_in_the_worktree() {
        for (name, value) in [
            ("core.hookspath", ".githooks"),
            ("core.hookspath", "hooks"),
            ("core.hookspath", "$HOME/hooks"),
            ("core.fsmonitor", "./watch"),
            ("diff.external", "tools/diff --fast"),
            ("diff.sql.textconv", "node_modules/.bin/show"),
            ("diff.sql.textconv", "$PWD/tools/show"),
            ("filter.a.b.clean", "A=1 exec 'tools/a b' %f"),
            (
                "filter.x.clean",
                "\"$(git rev-parse --show-toplevel)\"/tools/clean",
            ),
            (
                "filter.x.clean",
                "`git rev-parse --show-toplevel`/tools/clean",
            ),
            ("filter.x.clean", "clean-it"),
            ("filter.x.smudge", "cat | tools/smudge"),
            ("filter.x.process", "node filter"),
            ("filter.x.clean", "/usr/bin/python3 -B clean.py"),
            ("filter.x.clean", "\"/usr/bin/python\" -m nbstripout"),
            ("filter.x.clean", "sops --config=./rules"),
            ("filter.x.clean", "sed -f rules"),
            ("merge.x.driver", "sh -c 'cd . && ./merge %A'"),
            ("hook.x.command", "env tools/lint"),
            ("credential.helper", "!sh tools/cred"),
            ("credential.helper", "tools/cred"),
            ("core.pager", "tools/pager"),
            ("pager.diff", "tools/pager"),
            ("alias.st", "!./status"),
            ("submodule.x.update", "!./update"),
        ] {
            assert_eq!(found(&[(name, value)]), [name], "{value}");
        }
    }

    #[test]
    fn a_setting_that_names_no_file_of_the_worktree_is_not() {
        let settings = [
            ("core.hookspath", "~/hooks"),
            ("core.fsmonitor", "true"),
            ("core.editor", "vim"),
            ("core.pager", "delta --dark | less -R"),
            ("credential.helper", "store"),
            (
                "credential.https://x.helper",
                "!/usr/bin/gh auth git-credential",
            ),
            ("diff.external", "/opt/tools/diff --all"),
            ("diff.x.textconv", "$HOME/bin/show"),
            ("filter.lfs.clean", "git-lfs clean -- %f"),
            ("filter.x.clean", "sed -e s,a,b,"),
            ("filter.y.clean", "node /opt/filter.js"),
            ("filter.y.required", "true"),
            (
                "mergetool.meld.cmd",
                "meld \"$LOCAL\" \"$BASE\" \"$REMOTE\"",
            ),
            ("remote.origin.url", "../other"),
            ("remote.sandbox-ada.uploadpack", "$X/sbx"),
            ("submodule.x.update", "none"),
            ("alias.st", "status ./a"),
        ];
        assert_eq!(found(&settings), [""; 0]);
    }

    #[test]
    fn every_value_counts_but_not_what_brig_sets() {
        let both = [("core.hookspath", "hooks"), ("core.hookspath", "/hooks")];
        assert_eq!(found(&both), ["core.hookspath"]);
        let of_brig = b"local\0core.hookspath\n/hooks\0command\0core.hookspath\nhooks\0";
        assert_eq!(found_in(of_brig), [""; 0]);
    }
}
