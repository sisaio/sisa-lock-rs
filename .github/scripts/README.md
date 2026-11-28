# Repository setup

The GitHub settings that don't live in a workflow's own file are kept here and in the two files
next to this folder, so a change to one is a PR like any other. A change made only on GitHub
doesn't last: the next sync overwrites it.

| What | Kept in | Synced by |
| --- | --- | --- |
| Labels | [`.github/labels.yml`](../labels.yml) | The [`repo-settings`](../workflows/repo-settings.yml) workflow, on each push to `main` that changes the file; it runs `repo-settings.sh` |
| Milestones | [`.github/milestones.yml`](../milestones.yml) | The same workflow |

The rulesets on `main` and the `v*` tags, and the merge settings, come with CI in
[#2](https://github.com/sisaio/sisa-lock-rs/issues/2); the release setup with
[#12](https://github.com/sisaio/sisa-lock-rs/issues/12).

The scripts are the same files in every sisaio repository; only the YAML and JSON they read
differ.

## Labels and milestones

Edit the YAML file in a PR. The workflow syncs GitHub after the merge, with the built-in token,
and can also be run by hand from the Actions tab.

- A label that exists has its color and description updated. To rename one, give the new entry
  `was: "<old name>"`: the label is renamed, so it stays on its issues and PRs. The names under
  `delete` are removed, which takes them off every issue and PR. Any other label on GitHub is
  left alone.
- A milestone is matched by its title and keeps its number and its issues. Its description, due
  date (`due_on`) and state are updated; mark one `state: closed` once its release is published.
  One taken out of the file is left as it is.

There is no project board: an issue's labels, milestone and assignee say where it stands, as
[CONTRIBUTING.md](../../CONTRIBUTING.md#issues-labels-and-milestones) explains.

## Security

The script holds no secrets. `repo-settings.sh` runs in its workflow with the built-in token,
which can write issues, labels and milestones and nothing else.
