---
name: marcterm-worktree
description: "Move the active Marcterm bot panel when the user asks to work in a different Git worktree. Use for explicit worktree switches, continuing work on an existing branch checkout, or starting work in a newly requested worktree."
---

# Move this bot panel to its worktree

- If the user directs you to work in another checkout, resolve the exact checkout directory before starting work there. Use the user's path if given. For a branch name, find its checkout with `git worktree list --porcelain`. For a new worktree explicitly requested by the user, use the actual path returned by the creation command.
- Verify the destination is the worktree root with `git -C <destination> rev-parse --show-toplevel`. Do not guess if multiple checkouts fit the request. A quick read, search, or one-off command elsewhere is not a switch.
- If `marcterm_report_worktree` is available, call it once with that absolute root. It moves the same live panel automatically. Do not ask for confirmation. If the move is refused, tell the user why rather than saying it happened.
- Moving the panel does not change Pi's working directory. Use the new checkout explicitly for subsequent commands and file paths.
