# vr-ide shell integration for bash: marks each prompt and command with OSC 133 so the
# terminal knows where commands start and how they ended. Started with `bash --init-file`;
# it runs the user's own start-up files first and changes none of them. Modelled on VS Code's
# shellIntegration-bash.sh (src/vs/workbench/contrib/terminal/common/scripts/).

# Loaded once per shell.
if [[ -n "${VR_IDE_SHELL_INTEGRATION:-}" ]]; then
	builtin return
fi
VR_IDE_SHELL_INTEGRATION=1

# The user's own files, only when vr-ide started this shell (not when sourced by hand).
if [ "${VR_IDE_INJECTION:-}" == "1" ]; then
	if [ -z "${VR_IDE_SHELL_LOGIN:-}" ]; then
		if [ -r ~/.bashrc ]; then
			. ~/.bashrc
		fi
	else
		# What `-l` reads, as --init-file cannot be combined with it.
		if [ -r /etc/profile ]; then
			. /etc/profile
		fi
		if [ -r ~/.bash_profile ]; then
			. ~/.bash_profile
		elif [ -r ~/.bash_login ]; then
			. ~/.bash_login
		elif [ -r ~/.profile ]; then
			. ~/.profile
		fi
		builtin unset VR_IDE_SHELL_LOGIN
	fi
	builtin unset VR_IDE_INJECTION
fi

# The command of a trap (`trap -p` prints it quoted), kept exactly.
__vr_ide_get_trap() {
	builtin local -a terms
	builtin eval "terms=( $(trap -p "${1:-DEBUG}") )"
	builtin printf '%s' "${terms[2]:-}"
}

__vr_ide_in_command_execution="1"
__vr_ide_custom_PS1=""
__vr_ide_ran=""

__vr_ide_prompt_start() {
	builtin printf '\e]133;A\a'
}

__vr_ide_prompt_end() {
	builtin printf '\e]133;B\a'
}

# D with the exit status when a command ran, a bare D for an empty line; none before the
# first prompt. A line of only a subshell `( … )` runs no DEBUG trap and no preexec in this
# shell: it ran when the history grew, so its C comes here.
__vr_ide_command_complete() {
	if [[ -z "${__vr_ide_first_prompt:-}" ]]; then
		builtin return
	fi
	if [ -z "$__vr_ide_ran" ] && (( ${HISTCMD:-0} > ${__vr_ide_histcmd:-0} )); then
		__vr_ide_ran=1
		builtin printf '\e]133;C\a'
	fi
	if [ -z "$__vr_ide_ran" ]; then
		builtin printf '\e]133;D\a'
	else
		builtin printf '\e]133;D;%s\a' "$__vr_ide_status"
	fi
}

# Wraps PS1 in the prompt marks; wraps it again when the user set a new PS1.
__vr_ide_update_prompt() {
	if [ "$__vr_ide_in_command_execution" = "1" ]; then
		if [[ "$__vr_ide_custom_PS1" == "" || "$__vr_ide_custom_PS1" != "$PS1" ]]; then
			__vr_ide_original_PS1=$PS1
			__vr_ide_custom_PS1="\[$(__vr_ide_prompt_start)\]$__vr_ide_original_PS1\[$(__vr_ide_prompt_end)\]"
			PS1="$__vr_ide_custom_PS1"
		fi
		__vr_ide_in_command_execution="0"
	fi
}

__vr_ide_precmd() {
	__vr_ide_command_complete
	__vr_ide_ran=""
	__vr_ide_histcmd=${HISTCMD:-0}
	__vr_ide_first_prompt=1
	__vr_ide_update_prompt
}

# Whether the command bash is about to run is one of PROMPT_COMMAND's (vr-ide's own, or one a
# tool put in front after start-up, such as bash-preexec's `__bp_precmd_invoke_cmd "$_"`)
# rather than the user's: the first command of any entry, an entry being lines of commands.
__vr_ide_is_prompt_command() {
	if [[ $BASH_COMMAND == __vr_ide_prompt* ]]; then
		builtin return 0
	fi
	builtin local entry line
	for entry in ${PROMPT_COMMAND[@]+"${PROMPT_COMMAND[@]}"}; do
		while [[ -n $entry ]]; do
			line=${entry%%$'\n'*}
			if [[ $entry == *$'\n'* ]]; then
				entry=${entry#*$'\n'}
			else
				entry=""
			fi
			line=${line#"${line%%[![:space:]]*}"}
			if [[ -n $line && ($line == "$BASH_COMMAND" || $line == "$BASH_COMMAND;"* || $line == "$BASH_COMMAND "*) ]]; then
				builtin return 0
			fi
		done
	done
	builtin return 1
}

# C once the user's command line starts to run. A line that reaches a prompt command first was
# empty (no C, so it shows no command); a subshell-only line is caught in
# __vr_ide_command_complete.
__vr_ide_preexec() {
	if ! __vr_ide_is_prompt_command; then
		__vr_ide_ran=1
		if [[ -n "${__vr_ide_first_prompt:-}" ]]; then
			builtin printf '\e]133;C\a'
		fi
	fi
}

__vr_ide_preexec_only() {
	if [ "$__vr_ide_in_command_execution" = "0" ]; then
		__vr_ide_in_command_execution="1"
		__vr_ide_preexec
	fi
}

__vr_ide_restore_exit_code() {
	return "$1"
}

# The user's PROMPT_COMMAND runs first, seeing the command's own `$?`; then the marks.
__vr_ide_prompt_cmd_original() {
	__vr_ide_status="$?"
	builtin local cmd
	for cmd in "${__vr_ide_original_prompt_command[@]}"; do
		__vr_ide_restore_exit_code "${__vr_ide_status}"
		eval "${cmd:-}"
	done
	__vr_ide_precmd
}

__vr_ide_prompt_cmd() {
	__vr_ide_status="$?"
	__vr_ide_precmd
}

if [[ -n "${bash_preexec_imported:-}" ]]; then
	# The user's rc loaded bash-preexec, which owns PROMPT_COMMAND and the DEBUG trap: the marks
	# go into its hook arrays and both stay as they are (VS Code's shellIntegration-bash.sh).
	precmd_functions+=(__vr_ide_prompt_cmd)
	preexec_functions+=(__vr_ide_preexec_only)
else
	# A DEBUG trap of the user's own keeps running for every command, after the mark.
	__vr_ide_dbg_trap="$(__vr_ide_get_trap DEBUG)"
	if [[ -z "$__vr_ide_dbg_trap" ]]; then
		trap '__vr_ide_preexec_only "$_"' DEBUG
	elif [[ "$__vr_ide_dbg_trap" != '__vr_ide_preexec_all "$_"' ]]; then
		__vr_ide_preexec_all() {
			__vr_ide_preexec_only
			builtin eval "${__vr_ide_dbg_trap}"
		}
		trap '__vr_ide_preexec_all "$_"' DEBUG
	fi

	# PROMPT_COMMAND as a string or (bash 5.1+) an array.
	__vr_ide_original_prompt_command=(${PROMPT_COMMAND[@]+"${PROMPT_COMMAND[@]}"})
	builtin unset PROMPT_COMMAND
	if [[ -n "${__vr_ide_original_prompt_command[*]:-}" ]]; then
		PROMPT_COMMAND=__vr_ide_prompt_cmd_original
	else
		PROMPT_COMMAND=__vr_ide_prompt_cmd
	fi
fi

__vr_ide_update_prompt
