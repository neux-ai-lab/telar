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
  _telar_precmd() {
    local _telar_status=$?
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
