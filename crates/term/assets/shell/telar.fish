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
            echo end
        end >$__telar_state_file 2>/dev/null
    end
end
