# Telar shell integration for fish, loaded with `--init-command`.
# After each command, record cwd, PATH, alias definitions and exported variable
# NAMES (never values) for completions. Builtins and functions only.
if set -q TELAR_STATE_FILE
    set -g __telar_state_file $TELAR_STATE_FILE
    set -e TELAR_STATE_FILE
    set -g __telar_status 0
    set -g __telar_seq 0
    set -g __telar_ms ""
    set -g __telar_link ""
    function __telar_postexec --on-event fish_postexec
        set -g __telar_status $status
        set -g __telar_ms $CMD_DURATION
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
        # Command blocks: describe the command that just finished in the link
        # the prompt is wrapped in (drawn by fish_prompt below).
        set -g __telar_seq (math $__telar_seq + 1)
        set -l cwd (string escape --style=url -- $PWD)
        set -l style classic
        if set -q P9K_VERSION; or functions -q p10k
            set style powerlevel10k
        else if set -q STARSHIP_SHELL
            set style starship
        end
        set -g __telar_link (printf '\e]8;;telar://prompt?seq=%s&exit=%s&ms=%s&cwd=%s&style=%s\a' $__telar_seq $__telar_status "$__telar_ms" $cwd $style)
        set -g __telar_ms ""
    end

    # Wrap the user's prompts in invisible OSC 8 links: Telar finds them in the
    # grid and draws a block header instead of the prompt row. Prompts may be
    # redrawn several times per command, so they only print the stored link.
    if functions -q fish_prompt
        functions -c fish_prompt __telar_user_prompt
    else
        function __telar_user_prompt
            printf '%s> ' (prompt_pwd)
        end
    end
    # Run the user's prompt first: anything printed before it would reset
    # $status and $pipestatus, which prompts use to show a failure.
    function fish_prompt
        set -l text (__telar_user_prompt | string collect -N)
        printf '%s%s\e]8;;\a' $__telar_link "$text"
    end
    if functions -q fish_right_prompt
        functions -c fish_right_prompt __telar_user_right_prompt
        function fish_right_prompt
            set -l text (__telar_user_right_prompt | string collect -N)
            printf '\e]8;;telar://rprompt\a%s\e]8;;\a' "$text"
        end
    end
end
