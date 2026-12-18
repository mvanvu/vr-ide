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

# The prompt's `\#` into __vr_ide_count: the number of command lines bash read and ran. It
# grows by one for each line with a command, a subshell-only line too, and stays for an empty
# or comment-only line; history changes (`history -n`) and prompt hooks leave it as it is.
# `@P` needs bash 4.4; older bash keeps 0, so a subshell-only line there gets no mark.
if (( BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4) )); then
	__vr_ide_count_prompt='\#'
	__vr_ide_read_count() {
		__vr_ide_count=${__vr_ide_count_prompt@P}
	}
else
	__vr_ide_read_count() {
		__vr_ide_count=0
	}
fi

# D with the exit status when a command ran, a bare D for an empty line; none before the
# first prompt. A line of only a subshell `( … )` runs no DEBUG trap and no preexec in this
# shell: it ran when the command count grew, so its C comes here.
__vr_ide_command_complete() {
	if [[ -z "${__vr_ide_first_prompt:-}" ]]; then
		builtin return
	fi
	if [ -z "$__vr_ide_ran" ] && (( __vr_ide_count > ${__vr_ide_count_seen:-0} )); then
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
	__vr_ide_read_count
	__vr_ide_command_complete
	__vr_ide_ran=""
	__vr_ide_count_seen=$__vr_ide_count
	__vr_ide_first_prompt=1
	__vr_ide_update_prompt
}

# Copyright (c) 2017 Ryan Caloras and contributors, MIT License (https://github.com/rcaloras/bash-preexec)
# bash-preexec's __bp_trim_whitespace and __bp_in_prompt_command (rcaloras/bash-preexec, MIT):
# whether a command is one of PROMPT_COMMAND's, its entries split on newlines and semicolons,
# each trimmed, compared whole.
__vr_ide_trim_whitespace() {
	builtin local var=${1:?} text=${2:-}
	text="${text#"${text%%[![:space:]]*}"}"
	text="${text%"${text##*[![:space:]]}"}"
	builtin printf -v "$var" '%s' "$text"
}

__vr_ide_in_prompt_command() {
	builtin local prompt_command_array IFS=$'\n;'
	builtin read -rd '' -a prompt_command_array <<< "${PROMPT_COMMAND[*]:-}"
	builtin local trimmed_arg
	__vr_ide_trim_whitespace trimmed_arg "${1:-}"
	builtin local command trimmed_command
	for command in "${prompt_command_array[@]:-}"; do
		__vr_ide_trim_whitespace trimmed_command "$command"
		if [[ "$trimmed_command" == "$trimmed_arg" ]]; then
			builtin return 0
		fi
	done
	builtin return 1
}

# C once the user's command line starts to run. A line that reaches a prompt command first was
# empty (no C, so it shows no command); a subshell-only line is caught in
# __vr_ide_command_complete. VS Code's test for its own prompt functions; on the DEBUG trap
# path also bash-preexec's for the other PROMPT_COMMAND entries (bash-preexec, when loaded,
# has filtered them before it calls this).
__vr_ide_preexec() {
	if [[ $BASH_COMMAND == __vr_ide_prompt* ]]; then
		builtin return
	fi
	if [[ -z "${__vr_ide_bash_preexec:-}" ]] && __vr_ide_in_prompt_command "${BASH_COMMAND:-}"; then
		builtin return
	fi
	__vr_ide_ran=1
	if [[ -n "${__vr_ide_first_prompt:-}" ]]; then
		builtin printf '\e]133;C\a'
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
	__vr_ide_bash_preexec=1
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
