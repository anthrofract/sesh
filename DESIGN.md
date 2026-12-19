# sesh design

`sesh` is a placeholder name.

sesh is a Rust TUI and CLI for managing jj projects, their workspaces, and the multiplexer sessions and coding agents that run in them. It works with tmux and [rex](https://www.superlogical.com/rex/docs/installation). It replaces the `tms` tmux sessionizer script and goes further: every session gets its own jj workspace, a predefined set of windows and panes, and optionally a coding agent that starts with an initial prompt.

Inspiration: [majjit](https://github.com/anthrofract/majjit) for the TUI feel, [smth](https://github.com/amnn/smth) for jj-backed tmux session management.

## Principles

- Every action is available from both the CLI and the TUI. Both are thin layers over a shared core.
- CLI commands print their output as JSON only, so it can be used from scripts, agents, and Nushell (`from json`).
- sesh shells out to `jj`, `tmux`, and `rex` instead of using libraries.
- sesh works inside tmux or rex, and prefers rex when tmux runs inside it. The TUI needs one of them; the CLI commands also work outside both, where they use tmux and `sesh open` attaches to the session.
- sesh keeps no state of its own. It derives everything from the directory layout, jj, and the multiplexer.
- Start simple and add features incrementally.

## Model

There are two levels of organization: projects, and the workspaces within each project.

- A **root** is a directory listed in the config, such as `~/projects`, `~/repos`, or `~/work`.
- A **project** is a jj repo, colocated with git, whose default workspace lives at `<root>/<project>/default`. Project names must be unique across all roots; a duplicate is an error. Only jj repos are supported.
- A **workspace** is a jj workspace at `<root>/<project>/<workspace>`, a sibling of `default`. Secondary workspaces are colocated git worktrees. The directory name and the jj workspace name are always the same.
- A **session** is the multiplexer session for one workspace, named `<project>/<workspace>`. Each workspace has at most one session, and each session belongs to exactly one workspace. Its working directory is the workspace. Opening a workspace starts its session if it isn't running, and deleting a workspace kills its session. A new workspace has no session until it is opened, and a session can stop on its own, for example when the tmux server exits.

Example:

```
~/work/
  hashi/
    default/        # jj workspace "default", session "hashi/default"
    brave-otter/    # jj workspace "brave-otter", session "hashi/brave-otter"
~/projects/
  configs/
    default/
```

The `default` workspace holds the repo itself, so it cannot be deleted.

## Operations

- **New**: create a workspace without starting its session. Unless a revision is given, sesh uses the first local bookmark it finds among `main`, `master`, and `trunk`, in that order, falling back to `trunk()`. Unless a name is given, the name is two random words from the BIP39 English word list, such as `mobile-bean`. An initial agent prompt can be given.
- **Open**: create the workspace's session from the layout if it is not running, then switch to it. In rex, switching asks the Rex app to show the session, which needs Remote Control turned on in the app's settings.
- **Start**: create the workspace's session from the layout in the background, optionally giving the agent an initial prompt, without switching to it. It fails if the session is already running, or if a prompt is given but no agent pane is configured.
- **Delete**: forget the jj workspace, delete its directory, and kill the session as the very last step, so that deleting the workspace you are in still completes. There are no safety checks for now.
- **Clone**: clone a git repo as a colocated jj repo into `<root>/<project>/default`, without starting its session. The root must be one of the configured roots, named by its directory name. The project name defaults to the repo name in the URL.
- **List**: show projects, workspaces, sessions, and agent status.

## Configuration

A user TOML config file defines:

- The roots to search for projects.
- The session layout: the windows to create, in order. Each window's panes are equal-width columns, left to right. sesh types each pane's command into its shell, so quitting the command leaves a shell. A pane without a command is a plain shell, and without a layout a session is one shell.
- The shell rex starts in each pane. Rex otherwise starts the account's login shell, not the shell the Rex app is set to use. tmux uses its own `default-shell`.
- Per pane, an optional reopen command, used when opening an existing workspace whose session is not running. It defaults to the pane's normal command.
- At most one agent pane, which needs a command and a prompt command. When a session starts with a prompt, sesh sets `SESH_PROMPT` in the agent pane only and types the prompt command instead, which reads the variable in the shell's own syntax, such as `omp $env.SESH_PROMPT` in Nushell. New sessions focus the agent pane, or else the last pane.

```toml
shell = "nu"

[[windows]]
panes = [{ command = "nvim" }]

[[windows]]
panes = [
  { command = "majjit" },
  { agent = { command = "omp", prompt_command = "omp $env.SESH_PROMPT" } },
]
```

## Agents

The main agent feature is launching an agent such as omp in a pane of the session, optionally with an initial prompt that it starts processing immediately. A single command can create a workspace, open its session, and start the agent working on a task.

sesh tracks agent status (idle, working, blocked, done, error) through OSC 7501, the [Program Status Protocol](https://www.superlogical.com/rex/docs/build/program-status). tmux records each pane's status and exposes it as pane formats, which sesh reads. This needs a tmux build with OSC 7501 support; tmux 3.8 lacks it. sesh finds the agent pane by its place in the configured layout, the same way in tmux and rex, so it can tell the agent apart from shells, majjit, and other programs, and still finds it after it restarts in a new pane at the same place.

## TUI

- Feels like majjit: multi-key command sequences with transient-menu style help popups.
- Shows the commands run by each action and streams their output in the bottom panel. Page Up and Page Down scroll the output, and Esc dismisses it. Read-only lookups and refreshes stay quiet.
- Shows projects with their workspaces, including whether each session is running and the agent's status.
- Refreshes live, gathering data in the background so the UI never blocks.
- Quits after opening a workspace, so it suits running ad hoc, for example in a tmux popup or a rex floating layer.
- Rex doesn't report when a session was last viewed, so in rex the TUI orders projects by their last jj operation alone.

## Plan

1. Config, project and workspace discovery, and the core CLI operations: list, new, open, delete, with session layouts.
2. The TUI.
3. Agent status tracking and initial prompts.
4. Clone.

## Deferred

- Safety checks before deleting a workspace, such as unpushed changes.
- Post-create hooks and copying untracked files, such as `.env`, into new workspaces.
- Per-project layouts.
- Disk usage per workspace.
- Detailed TUI design.
