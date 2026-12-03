# Telar shell integration for fish, loaded with `--init-command`.
# After each command, record cwd, PATH, alias definitions and exported variable
# NAMES (never values) for completions. Builtins and functions only.
if set -q TELAR_STATE_FILE
    set -g __telar_state_file $TELAR_STATE_FILE
    set -e TELAR_STATE_FILE
    set -g __telar_status 0
    function __telar_postexec --on-event fish_postexec
        set -g __telar_status $status
    end
    function __telar_prompt --on-event fish_prompt
        begin
            printf 'shell\tfish\nstatus\t%s\ncwd\t%s\npath\t%s\n' $__telar_status $PWD (string join : -- $PATH)
            echo env-begin
            set --export --names
            echo env-end
            echo aliasdef-begin
            alias
            echo aliasdef-end
            echo function-begin
            builtin functions --names
            echo function-end
            # Use Fish's own tokenizer. Only literal command-position abbreviations
            # are portable to the composer; skip regex, callbacks and other options.
            abbr --show | while read --tokenize --array _telar_def
                if test "$_telar_def[1]" != abbr; or test "$_telar_def[2]" != -a
                    continue
                end
                set -e _telar_def[1..2]
                if test "$_telar_def[1]" = --
                    set -e _telar_def[1]
                end
                if test (count $_telar_def) -eq 2
                    and not string match -qr '^-|[[:space:]]' -- "$_telar_def[1]"
                    and not string match -qr '[\r\n]' -- "$_telar_def[2]"
                    printf 'abbr\t%s\t%s\n' "$_telar_def[1]" "$_telar_def[2]"
                end
            end
            echo end
        end >$__telar_state_file 2>/dev/null
    end
end
