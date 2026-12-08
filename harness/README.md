# Harness (scaffold)

## Contents
- `~/.config/opencode/AGENTS.md` : global rules (outside this repo).
- `project/PROJECT.md`           : info specific to this repo (to fill in).
- `TASK.example.md`              : task template.
- `TASK.md`                      : current task (create by copying).

## Usage
1. Fill in `project/PROJECT.md`.
2. Copy `TASK.example.md` to `TASK.md` and fill in the goal.
3. Tell the agent: "read `harness/TASK.md` and execute step 1".

## Copying to another project
Copy `harness/` and recreate `project/`.

> These files only influence the agent when they are read.
