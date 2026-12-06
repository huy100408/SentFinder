-- "Install SentFinder.app": a double-click front end for scripts/install-macos.sh.
--
-- The installer is interactive (workspace join, agent setup), so it runs in a
-- Terminal window rather than hidden behind a progress bar. The .command file is
-- written at run time instead of being shipped in the bundle: a file extracted
-- from a downloaded zip inherits the quarantine flag and would trigger a second
-- Gatekeeper prompt, while a freshly written one does not. Opening it with
-- `open -a Terminal` also avoids an Automation ("wants to control Terminal")
-- permission prompt.
--
-- Built by scripts/build-macos-installer.sh; INSTALL_COMMAND is replaced at build time.

on run
	set installCmd to "INSTALL_COMMAND"
	-- `with icon note` shows the generic applet icon, so point at the bundled one.
	try
		set appIcon to alias ((path to me as text) & "Contents:Resources:applet.icns")
	on error
		set appIcon to note
	end try
	try
		display dialog "SentFinder will be installed for this Mac user." & return & return & ¬
			"A Terminal window opens and runs the official installer. It downloads the latest release from GitHub, checks its SHA-256, installs SentFinder and the sentfinder command-line tool, then offers to join a workspace and connect your agents. You can skip any question." & return & return & ¬
			"Command:" & return & installCmd ¬
			with title "Install SentFinder" buttons {"Cancel", "Install"} default button "Install" cancel button "Cancel" with icon appIcon
	on error number -128
		return
	end try

	set scriptPath to (POSIX path of (path to temporary items)) & "install-sentfinder.command"
	set body to "clear" & linefeed & ¬
		"echo 'Installing SentFinder…'" & linefeed & ¬
		"echo" & linefeed & ¬
		installCmd & linefeed & ¬
		"status=$?" & linefeed & ¬
		"echo" & linefeed & ¬
		"if [ $status -eq 0 ]; then echo 'SentFinder is installed. You can close this window.'; else echo \"The installer stopped (exit $status). Scroll up for the reason, or see https://github.com/huy100408/SentFinder#install\"; fi" & linefeed

	do shell script "printf '%s\\n' '#!/bin/bash' > " & quoted form of scriptPath & ¬
		" && printf '%s' " & quoted form of body & " >> " & quoted form of scriptPath & ¬
		" && chmod 700 " & quoted form of scriptPath & ¬
		" && open -a Terminal " & quoted form of scriptPath
end run
