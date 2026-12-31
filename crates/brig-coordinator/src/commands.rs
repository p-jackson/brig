use std::collections::BTreeMap;

const VALUES_THAT_ARE_COMMANDS: [&str; 17] = [
    "askpass",
    "clean",
    "command",
    "diff.external",
    "difffilter",
    "driver",
    "editor",
    "fsmonitor",
    "helper",
    "pager",
    "process",
    "program",
    "smudge",
    "sshcommand",
    "textconv",
    "cmd",
    "uploadpack",
];
const RUN_ANOTHER: [&str; 6] = ["command", "env", "exec", "nice", "nohup", "time"];
const RUN_A_FILE: [&str; 12] = [
    ".", "bash", "bun", "dash", "deno", "node", "perl", "php", "ruby", "sh", "source", "zsh",
];
const RUN_WHAT_THE_DIRECTORY_SAYS: [&str; 6] = ["just", "make", "npm", "npx", "pnpm", "yarn"];

pub fn that_run_files_of_the_worktree(listed: &[u8]) -> Vec<String> {
    let mut settings = BTreeMap::new();
    let listed = String::from_utf8_lossy(listed);
    let mut parts = listed.split('\0');
    while let (Some(scope), Some(setting)) = (parts.next(), parts.next()) {
        if scope != "command"
            && let Some((name, value)) = setting.split_once('\n')
        {
            settings.insert(name, value);
        }
    }
    let run_a_file = settings.into_iter().filter(|&(name, value)| {
        if name == "core.hookspath" {
            return !value.is_empty() && is_relative(value);
        }
        if name.starts_with("alias.") {
            return value.strip_prefix('!').is_some_and(runs_a_relative_file);
        }
        let is_a_command = name.starts_with("pager.")
            || VALUES_THAT_ARE_COMMANDS.iter().any(|command| {
                let before = name.strip_suffix(command);
                before.is_some_and(|before| before.is_empty() || before.ends_with('.'))
            });
        is_a_command && runs_a_relative_file(value)
    });
    run_a_file.map(|(name, _)| name.into()).collect()
}

fn is_relative(path: &str) -> bool {
    !path.starts_with(['/', '~', '$', '`', '%'])
}

fn runs_a_relative_file(command: &str) -> bool {
    let commands = commands_in(command);
    commands.iter().any(|words| is_run_from_here(words))
}

fn is_run_from_here(words: &[String]) -> bool {
    let is_set_before = |word: &str| {
        let name = word.split_once('=').map(|(name, _)| name);
        name.is_some_and(|name| !name.contains('/'))
    };
    let mut words = words
        .iter()
        .map(String::as_str)
        .skip_while(|word| is_set_before(word) || RUN_ANOTHER.contains(word));
    let Some(program) = words.next() else {
        return false;
    };
    if program.contains('/') && is_relative(program) {
        return true;
    }
    let name = program.rsplit('/').next().unwrap_or(program);
    if RUN_WHAT_THE_DIRECTORY_SAYS.contains(&name) {
        return true;
    }
    let is_python = name.starts_with("python");
    if !is_python && !RUN_A_FILE.contains(&name) {
        return false;
    }
    while let Some(word) = words.next() {
        match word {
            "-m" if is_python => return true,
            "-c" if !is_python => return words.next().is_some_and(runs_a_relative_file),
            "-c" | "-e" => return false,
            _ if word.starts_with('-') => {}
            _ => return is_relative(word),
        }
    }
    false
}

fn commands_in(line: &str) -> Vec<Vec<String>> {
    let mut commands = vec![Vec::new()];
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut letters = line.chars();
    while let Some(letter) = letters.next() {
        match letter {
            _ if quote == Some(letter) => quote = None,
            '\\' if quote != Some('\'') => word.get_or_insert_default().extend(letters.next()),
            _ if quote.is_some() => word.get_or_insert_default().push(letter),
            '\'' | '"' => {
                quote = Some(letter);
                word.get_or_insert_default();
            }
            ' ' | '\t' | '\n' | ';' | '|' | '&' | '(' | ')' => {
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

    fn found(settings: &[(&str, &str)]) -> Vec<String> {
        let listed: Vec<_> = settings
            .iter()
            .map(|(name, value)| format!("global\0{name}\n{value}\0"))
            .collect();
        that_run_files_of_the_worktree(listed.concat().as_bytes())
    }

    #[test]
    fn a_setting_that_names_a_relative_program_is_found() {
        for (name, value) in [
            ("core.hookspath", ".githooks"),
            ("core.hookspath", "hooks"),
            ("core.fsmonitor", "./watch"),
            ("diff.external", "tools/diff --fast"),
            ("diff.sql.textconv", "node_modules/.bin/show"),
            ("filter.a.b.clean", "A=1 exec 'tools/a b' %f"),
            ("filter.x.smudge", "cat | tools/smudge"),
            ("filter.x.process", "node filter.js"),
            ("filter.x.clean", "/usr/bin/python3 -B clean.py"),
            ("filter.x.clean", "\"/usr/bin/python\" -m nbstripout"),
            ("merge.x.driver", "sh -c 'cd . && ./merge %A'"),
            ("hook.x.command", "npx lint"),
            ("core.pager", "tools/pager"),
            ("pager.diff", "tools/pager"),
            ("alias.st", "!./status"),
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
            ("diff.external", "/opt/tools/diff a/b"),
            ("diff.x.textconv", "$HOME/bin/show"),
            ("filter.lfs.clean", "git-lfs clean -- %f"),
            ("filter.x.clean", "sed -e s/a/b/"),
            ("filter.y.clean", "node /opt/filter.js"),
            ("filter.y.smudge", "perl -e 'print a/b'"),
            ("filter.y.required", "true"),
            ("remote.origin.url", "../other"),
            ("alias.st", "status ./a"),
        ];
        assert_eq!(found(&settings), [""; 0]);
    }

    #[test]
    fn the_last_value_counts_and_what_brig_sets_does_not() {
        let last = [("core.hookspath", "hooks"), ("core.hookspath", "/hooks")];
        assert_eq!(found(&last), [""; 0]);
        let of_brig = b"local\0core.hookspath\nhooks\0command\0core.hookspath\n/dev/null\0";
        assert_eq!(that_run_files_of_the_worktree(of_brig), ["core.hookspath"]);
    }
}
