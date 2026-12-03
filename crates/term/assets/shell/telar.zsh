# Telar: after each command, record cwd, PATH, alias definitions and exported
# variable NAMES (never values) for completions. Builtins only: no processes.
[[ -n "$TELAR_STATE_FILE" ]] || builtin return 0
typeset -g _telar_state_file="$TELAR_STATE_FILE"
builtin unset TELAR_STATE_FILE
builtin zmodload zsh/parameter
_telar_precmd() {
  local _telar_status=$? _telar_k
  {
    builtin print -r -- "shell	zsh"
    builtin print -r -- "status	$_telar_status"
    builtin print -r -- "cwd	$PWD"
    builtin print -r -- "path	$PATH"
    for _telar_k in ${(k)parameters[(R)*export*]}; do
      builtin print -r -- "env	$_telar_k"
    done
    for _telar_k in ${(k)aliases}; do
      builtin print -r -- "alias	$_telar_k	${aliases[$_telar_k]//$'\n'/ }"
    done
    for _telar_k in ${(k)functions}; do
      builtin print -r -- "function	$_telar_k"
    done
    builtin print -r -- "end"
  } >| "$_telar_state_file" 2>/dev/null
  builtin return $_telar_status
}
# First, so `$?` is still the user's command status.
typeset -ga precmd_functions
precmd_functions=(_telar_precmd ${precmd_functions:#_telar_precmd})
