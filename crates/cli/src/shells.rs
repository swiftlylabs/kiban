pub(crate) const SCRIPTS: &[(&str, &str)] = &[
    (
        "bash",
        r#"_{name}_complete() {
    local line cur words prefix="" part
    # COMP_WORDS splits at = and :, so the line is split again at spaces only.
    read -ra words <<< "${COMP_LINE:0:COMP_POINT}"
    [[ ${COMP_LINE:0:COMP_POINT} == *[[:space:]] ]] && words+=("")
    cur=${words[${#words[@]}-1]}
    # Bash replaces only what follows = or :, so what precedes it is cut from the candidates.
    [[ $COMP_WORDBREAKS == *=* && $cur == *=* ]] && prefix=${cur%"${cur##*=}"}
    if [[ $COMP_WORDBREAKS == *:* && $cur == *:* ]]; then
        part=${cur%"${cur##*:}"}
        (( ${#part} > ${#prefix} )) && prefix=$part
    fi
    COMPREPLY=()
    while IFS= read -r line; do
        line=${line%%$'\t'*}
        line=${line#"$prefix"}
        printf -v line %q "$line"
        COMPREPLY+=("$line")
    done < <("$1" __complete "=$cur" "${words[@]:1:${#words[@]}-2}" 2>/dev/null)
}
complete -o default -F _{name}_complete {name}
"#,
    ),
    (
        "fish",
        r#"function __{name}_complete
    set -l words (commandline -opc)
    set -l current (commandline -ct)
    $words[1] __complete "=$current" $words[2..-1] 2>/dev/null
end
complete -c {name} -f -a '(__{name}_complete)'
complete -c {name} -n 'not __{name}_complete | string length -q' -F
"#,
    ),
    (
        "powershell",
        r#"Register-ArgumentCompleter -Native -CommandName '{name}', '{name}.exe' -ScriptBlock {
    param($wordToComplete, $commandAst, $cursorPosition)
    $words = @($commandAst.CommandElements | Select-Object -Skip 1 |
        Where-Object { $_.Extent.EndOffset -lt $cursorPosition } |
        ForEach-Object { $_.Extent.Text.Trim('"', "'") })
    & $commandAst.CommandElements[0].Extent.Text __complete "=$wordToComplete" @words 2>$null | ForEach-Object {
        $value, $help = $_ -split [char]9, 2
        if (-not $help) { $help = $value }
        $text = if ($value -match '\s') { "'$value'" } else { $value }
        [System.Management.Automation.CompletionResult]::new($text, $value, 'ParameterValue', $help)
    }
}
"#,
    ),
    (
        "zsh",
        r#"#compdef {name}
_{name}() {
    local line value
    local -a found
    for line in "${(@f)$("${words[1]}" __complete "=${words[CURRENT]}" "${(@)words[2,CURRENT-1]}" 2>/dev/null)}"; do
        [[ -n $line ]] || continue
        value=${line%%$'\t'*}
        found+=("${value//:/\\:}:${line#*$'\t'}")
    done
    if (( ${#found} )); then _describe '{name}' found; else _files; fi
}
if [[ ${funcstack[1]} == _{name} ]]; then _{name} "$@"; else compdef _{name} {name}; fi
"#,
    ),
];
