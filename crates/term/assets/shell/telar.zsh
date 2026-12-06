# Telar: after each command, record cwd, PATH, alias definitions and exported
# variable NAMES (never values) for completions. Builtins only: no processes.
[[ -n "$TELAR_STATE_FILE" ]] || builtin return 0
typeset -g _telar_state_file="$TELAR_STATE_FILE"
builtin unset TELAR_STATE_FILE
builtin zmodload zsh/parameter
typeset -gi _telar_status=0
_telar_precmd() {
  _telar_status=$?
  local _telar_k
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

# Command blocks: wrap the prompt in an invisible OSC 8 link that describes the
# command that just finished (exit status, duration, folder). Telar finds these
# links in the grid and draws a block header instead of the prompt row.
builtin zmodload zsh/datetime 2>/dev/null
typeset -gi _telar_seq=0
typeset -g _telar_t0= _telar_open= _telar_ropen=
typeset -g _telar_close=$'%{\e]8;;\a%}'
_telar_preexec() { _telar_t0=$EPOCHREALTIME }
# Percent-encodes every byte outside [A-Za-z0-9/._~-]; the result is also safe
# inside a prompt (no `$`, backslash or backtick, and `%` is doubled).
_telar_urlencode() {
  builtin emulate -L zsh
  builtin setopt no_multibyte
  local _telar_in=$1 _telar_c _telar_hex
  REPLY=
  local -i _telar_i
  for (( _telar_i = 1; _telar_i <= ${#_telar_in}; _telar_i++ )); do
    _telar_c=${_telar_in[_telar_i]}
    if [[ $_telar_c == [A-Za-z0-9/._~-] ]]; then
      REPLY+=$_telar_c
    else
      builtin printf -v _telar_hex '%%%02X' "'$_telar_c"
      REPLY+=$_telar_hex
    fi
  done
}
_telar_prompt() {
  local _telar_ms=
  if [[ -n $_telar_t0 && -n $EPOCHREALTIME ]]; then
    local -i _telar_elapsed
    (( _telar_elapsed = (EPOCHREALTIME - _telar_t0) * 1000 ))
    _telar_ms=$_telar_elapsed
  fi
  _telar_t0=
  _telar_urlencode "$PWD"
  local _telar_style=classic
  if [[ -n $P9K_VERSION ]] || (( $+functions[p10k] )); then
    _telar_style=powerlevel10k
  elif [[ -n $STARSHIP_SHELL || -n $STARSHIP_SESSION_KEY ]] || (( $+functions[prompt_starship_precmd] )); then
    _telar_style=starship
  fi
  (( _telar_seq++ ))
  # Themes may rebuild PROMPT each time; only strip our own previous wrap.
  if [[ -n $_telar_open ]]; then
    PROMPT=${PROMPT#"$_telar_open"}
    PROMPT=${PROMPT%"$_telar_close"}
    RPROMPT=${RPROMPT#"$_telar_ropen"}
    RPROMPT=${RPROMPT%"$_telar_close"}
  fi
  _telar_open=$'%{\e]8;;'"telar://prompt?seq=$_telar_seq&exit=$_telar_status&ms=$_telar_ms&cwd=${REPLY//\%/%%}&style=$_telar_style"$'\a%}'
  PROMPT="$_telar_open$PROMPT$_telar_close"
  # The right prompt sits on the command row; mark it so it is not read as input.
  if [[ -n $RPROMPT ]]; then
    _telar_ropen=$'%{\e]8;;telar://rprompt\a%}'
    RPROMPT="$_telar_ropen$RPROMPT$_telar_close"
  else
    _telar_ropen=
  fi
  # Stay last, after themes that set PROMPT in their own precmd.
  precmd_functions=(${precmd_functions:#_telar_prompt} _telar_prompt)
}
typeset -ga preexec_functions
preexec_functions=(${preexec_functions:#_telar_preexec} _telar_preexec)
precmd_functions=(${precmd_functions:#_telar_prompt} _telar_prompt)
