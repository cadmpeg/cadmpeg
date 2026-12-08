PR: not opened (draft to be opened from the fork branch api-burn/sw-classmap-refusal-loss).
Proved: fmt and preflight_loss_codes pass. Tests and clippy NOT run: buildq refuses this worktree path (not under ~/Documents/GitHub) and cargo is blocked here.
Left: run cargo test/clippy via CI or buildq; confirm the new test holds on ftc_08 (assumes at least one lane's scan ends short).
No open cadmpeg PR or issue covers this item (#2683 is about walk stops).
