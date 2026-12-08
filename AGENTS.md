# AGENTS.md (harness scaffold)

Entry point for working with an agent in this directory.

## How to use this harness
1. Global rules: `~/.config/opencode/AGENTS.md`.
2. Fill in `harness/project/PROJECT.md` (project-specific).
3. For a task: copy the template below into `harness/TASK.md`, then ask the agent: "read `harness/TASK.md` and execute step 1".

## Context rule
These files only take effect when they are read. Keep `TASK.md` short and explicit.

## Structure
- `~/.config/opencode/AGENTS.md` -> global collaboration rules
- `harness/project/PROJECT.md`  -> this project's info (to fill in)
- `harness/TASK.md`             -> current task (ephemeral, create by copying)

## Task template (copy into `harness/TASK.md`)
```md
# Task

## Goal
(what we want to achieve)

## Context
(links, files, useful constraints)

## Constraints
- (e.g. no refactor out of scope, no push without agreement)

## Definition of done
- [ ] ...
- [ ] Tests/validation pass

## Validation
- command: (e.g. `...`)
- expected result: (e.g. success)

## Out of scope
- ...
```
