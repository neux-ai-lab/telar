# Telar shell integration for zsh, loaded through ZDOTDIR=<this dir>.
# Restore the user's ZDOTDIR first so every other startup file is theirs.
if [[ -n "${TELAR_ZDOTDIR_ORIG+x}" ]]; then
  ZDOTDIR="$TELAR_ZDOTDIR_ORIG"
  builtin unset TELAR_ZDOTDIR_ORIG
else
  builtin unset ZDOTDIR
fi
typeset -g _telar_dir="${${(%):-%x}:A:h}"
if [[ -f "${ZDOTDIR:-$HOME}/.zshenv" ]]; then
  builtin source "${ZDOTDIR:-$HOME}/.zshenv"
fi
if [[ -o interactive && -r "$_telar_dir/telar.zsh" ]]; then
  builtin source "$_telar_dir/telar.zsh"
fi
builtin unset _telar_dir
