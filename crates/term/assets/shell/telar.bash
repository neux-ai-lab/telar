# Telar shell integration for bash, started as `bash --init-file <this file>`.
# --init-file replaces startup, so load the files for the requested mode.
if [ "$TELAR_BASH_LOGIN" = 1 ]; then
  unset TELAR_BASH_LOGIN
  if [ -r /etc/profile ]; then . /etc/profile; fi
  if [ -r "$HOME/.bash_profile" ]; then . "$HOME/.bash_profile"
  elif [ -r "$HOME/.bash_login" ]; then . "$HOME/.bash_login"
  elif [ -r "$HOME/.profile" ]; then . "$HOME/.profile"
  elif [ -r "$HOME/.bashrc" ]; then . "$HOME/.bashrc"
  fi
elif [ -r "$HOME/.bashrc" ]; then . "$HOME/.bashrc"
fi

# After each command, record cwd, PATH, alias definitions and exported variable
# NAMES (never values) for completions. Builtins only: no processes per prompt.
if [ -n "$TELAR_STATE_FILE" ]; then
  _telar_state_file="$TELAR_STATE_FILE"
  unset TELAR_STATE_FILE
  _telar_status=0
  _telar_precmd() {
    _telar_status=$?
    {
      printf 'shell\tbash\nstatus\t%s\ncwd\t%s\npath\t%s\n' "$_telar_status" "$PWD" "$PATH"
      printf 'env-begin\n'; builtin compgen -e; printf 'env-end\n'
      printf 'aliasdef-begin\n'; builtin alias -p; printf 'aliasdef-end\n'
      printf 'function-begin\n'; builtin compgen -A function; printf 'function-end\n'
      printf 'end\n'
    } >| "$_telar_state_file" 2>/dev/null
    return $_telar_status
  }
  # First, so `$?` is still the user's command status. Bash 5.1+ allows arrays.
  case "$(declare -p PROMPT_COMMAND 2>/dev/null)" in
    "declare -a"*) PROMPT_COMMAND=(_telar_precmd "${PROMPT_COMMAND[@]}") ;;
    *) PROMPT_COMMAND="_telar_precmd${PROMPT_COMMAND:+;$PROMPT_COMMAND}" ;;
  esac
fi

# Command blocks: wrap the prompt in an invisible OSC 8 link that describes the
# command that just finished (exit status, duration, folder). Telar finds these
# links in the grid and draws a block header instead of the prompt row.
if [ -n "$_telar_state_file" ]; then
  _telar_seq=0
  _telar_t0=0
  _telar_open=
  _telar_close='\[\e]8;;\a\]'
  # Percent-encodes every byte outside [A-Za-z0-9/._~-]; also safe in PS1.
  _telar_urlencode() {
    local LC_ALL=C _telar_in=$1 _telar_c _telar_hex _telar_i
    REPLY=
    for (( _telar_i = 0; _telar_i < ${#_telar_in}; _telar_i++ )); do
      _telar_c=${_telar_in:_telar_i:1}
      case "$_telar_c" in
        [A-Za-z0-9/._~-]) REPLY+=$_telar_c ;;
        *) printf -v _telar_hex '%%%02X' "'$_telar_c"; REPLY+=$_telar_hex ;;
      esac
    done
  }
  _telar_prompt() {
    local _telar_ms=
    if [ "$_telar_t0" != 0 ] && [ -n "$EPOCHREALTIME" ]; then
      local _telar_now=${EPOCHREALTIME/./}
      _telar_ms=$(( (_telar_now - _telar_t0) / 1000 ))
    fi
    _telar_t0=0
    _telar_urlencode "$PWD"
    local _telar_style=classic
    if [ -n "$P9K_VERSION" ]; then _telar_style=powerlevel10k
    elif [ -n "$STARSHIP_SHELL" ] || [ -n "$STARSHIP_SESSION_KEY" ] || declare -F __starship_precmd >/dev/null; then _telar_style=starship
    fi
    _telar_seq=$(( _telar_seq + 1 ))
    if [ -n "$_telar_open" ]; then
      PS1=${PS1#"$_telar_open"}
      PS1=${PS1%"$_telar_close"}
    fi
    _telar_open="\\[\\e]8;;telar://prompt?seq=$_telar_seq&exit=$_telar_status&ms=$_telar_ms&cwd=$REPLY&style=$_telar_style\\a\\]"
    PS1="$_telar_open$PS1$_telar_close"
  }
  # Bash 5 has EPOCHREALTIME; PS0 runs when a command starts. The array index
  # is arithmetic, so it stores the start time and expands to nothing.
  if [ -n "$EPOCHREALTIME" ]; then
    PS0='${_telar_none[_telar_t0=${EPOCHREALTIME/./}]}'"$PS0"
  fi
  case "$(declare -p PROMPT_COMMAND 2>/dev/null)" in
    "declare -a"*) PROMPT_COMMAND=("${PROMPT_COMMAND[@]}" _telar_prompt) ;;
    *) PROMPT_COMMAND="${PROMPT_COMMAND:+$PROMPT_COMMAND;}_telar_prompt" ;;
  esac
fi
