//! Shell completion: the scripts ask the binary (`pushee __complete ...`) for
//! candidates, so they always match the installed command tree.

use clap::Command;

use crate::error::{usage, CliError};

fn find_arg<'a>(cmd: &'a Command, name: &str) -> Option<&'a clap::Arg> {
    cmd.get_arguments().find(|a| {
        a.get_long() == Some(name)
            || (name.chars().count() == 1 && a.get_short() == name.chars().next())
    })
}

fn takes_value(cmd: &Command, name: &str) -> bool {
    find_arg(cmd, name).is_some_and(|a| a.get_action().takes_values())
}

fn is_group(cmd: &Command) -> bool {
    cmd.has_subcommands()
}

/// Completion candidates. `words` are the arguments typed so far (without the
/// program name); the last one is the word being completed.
pub fn complete(root: &Command, words: &[String]) -> Vec<String> {
    let mut root = root.clone();
    root.build();
    let (cur, words) = match words.split_last() {
        Some((c, w)) => (c.as_str(), w),
        None => ("", words),
    };
    let mut cmd = &root;
    let mut at_root = true;
    let mut prev_flag = String::new();
    let mut i = 0;
    while i < words.len() {
        let w = &words[i];
        prev_flag.clear();
        if w.starts_with('-') {
            let name = w.trim_start_matches('-');
            if !name.contains('=') && takes_value(cmd, name) {
                if i + 1 < words.len() {
                    i += 1;
                } else {
                    prev_flag = name.to_string();
                }
            }
            i += 1;
            continue;
        }
        if at_root && w == "help" {
            i += 1;
            continue;
        }
        if is_group(cmd) {
            if let Some(next) = cmd.find_subcommand(w) {
                cmd = next;
                at_root = false;
            }
        }
        i += 1;
    }
    let filter = |list: &[&str]| {
        list.iter()
            .filter(|s| s.starts_with(cur))
            .map(|s| s.to_string())
            .collect()
    };
    match prev_flag.as_str() {
        "output" | "o" => return filter(&["table", "json", "yaml"]),
        "platform" => return filter(&["ios", "android", "web"]),
        "client" => return filter(&["claude-code", "claude-desktop", "cursor"]),
        "" => {}
        _ => return vec![],
    }
    let mut out: Vec<String> = vec![];
    if cur.starts_with('-') {
        for a in cmd.get_arguments() {
            if a.is_hide_set() || a.is_positional() {
                continue;
            }
            if is_group(cmd) && !a.is_global_set() && a.get_id() != "help" {
                continue;
            }
            if let Some(l) = a.get_long() {
                let name = format!("--{l}");
                if name.starts_with(cur) {
                    out.push(name);
                }
            }
        }
        if "--help".starts_with(cur) {
            out.push("--help".into());
        }
    } else if is_group(cmd) {
        for ch in cmd.get_subcommands() {
            if ch.is_hide_set() || (ch.get_name() == "help" && !at_root) {
                continue;
            }
            if ch.get_name().starts_with(cur) {
                out.push(ch.get_name().to_string());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The completion script for bash, zsh, fish or powershell.
pub fn script(shell: &str, prog: &str) -> Result<String, CliError> {
    let s = match shell {
        "bash" => format!(
            r#"# bash completion for {p}
# Load it with:  source <({p} completion bash)
_{p}_complete() {{
    local cur="${{COMP_WORDS[COMP_CWORD]}}"
    local IFS=$'\n'
    COMPREPLY=( $({p} __complete "${{COMP_WORDS[@]:1:COMP_CWORD-1}}" "$cur" 2>/dev/null) )
    return 0
}}
complete -o default -F _{p}_complete {p}
"#,
            p = prog
        ),
        "zsh" => format!(
            r#"#compdef {p}
# zsh completion for {p}
# Load it with:  source <({p} completion zsh)
# or save it as _{p} in a directory of your $fpath.
_{p}() {{
    local -a candidates
    candidates=("${{(@f)$({p} __complete "${{(@)words[2,CURRENT-1]}}" "${{words[CURRENT]}}" 2>/dev/null)}}")
    if (( ${{#candidates}} )) && [[ -n "${{candidates[1]}}" ]]; then
        compadd -a candidates
    else
        _files
    fi
}}
if [[ "$funcstack[1]" = "_{p}" ]]; then
    _{p} "$@"
else
    compdef _{p} {p}
fi
"#,
            p = prog
        ),
        "fish" => format!(
            r#"# fish completion for {p}
# Load it with:  {p} completion fish | source
function __{p}_complete
    set -l tokens (commandline -opc)
    set -e tokens[1]
    {p} __complete $tokens (commandline -ct) 2>/dev/null
end
complete -c {p} -f -a '(__{p}_complete)'
"#,
            p = prog
        ),
        "powershell" | "pwsh" => format!(
            r#"# PowerShell completion for {p}
# Load it with:  {p} completion powershell | Out-String | Invoke-Expression
Register-ArgumentCompleter -Native -CommandName '{p}' -ScriptBlock {{
    param($wordToComplete, $commandAst, $cursorPosition)
    $words = @($commandAst.CommandElements | Select-Object -Skip 1 | ForEach-Object {{ $_.ToString() }})
    if ($wordToComplete -ne '' -and $words.Count -gt 0) {{ $words = @($words | Select-Object -First ($words.Count - 1)) }}
    & '{p}' __complete @words $wordToComplete 2>$null | ForEach-Object {{
        [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_)
    }}
}}
"#,
            p = prog
        ),
        _ => {
            return Err(usage(format!(
                "unknown shell {shell:?} (use bash, zsh, fish or powershell)"
            )))
        }
    };
    Ok(s)
}
