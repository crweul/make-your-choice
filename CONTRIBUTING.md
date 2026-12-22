# Contributing to Make Your Choice

Thanks for wanting to help. I maintain Make Your Choice on my own and review every line by hand, so these rules keep pull requests small enough to review properly. PRs that don't follow them are closed without review. You're welcome to resubmit the work as smaller PRs.

## The rules

1. **One feature or subject per PR.** A PR covers one feature, one bug, or one area of the app, such as the latency display. Related changes belong together: a fix plus its test, or a feature plus the setting that controls it. Anything unrelated goes in its own PR.
2. **Open an issue first.** Every PR links an issue (`Closes #123`). For anything bigger than a small bug fix, wait until I've agreed to the idea in the issue before you write code.
3. **Keep it small.** Aim for under 400 changed lines. Lockfiles and images don't count. A check fails larger PRs unless we agreed on the size in the issue first.
4. **Leave maintainer-only files alone.** I change these myself:
    - the version number (in `Cargo.toml`) and releases
    - `README.md`, screenshots, branding, credits and donation links
    - everything in `.github/` (workflows, templates, code owners)
    - `LICENSE`
5. **No drive-by changes.** Don't reformat, rename or move code your change doesn't need.
6. **Say how you tested it.** Which system (your Windows version, or your Linux distribution and whether you used the AppImage or the .deb package), which launcher (Steam, Epic Games, Microsoft Store) and what you checked.
7. **You're responsible for every line.** If you used AI tools, say so in your own words in the "AI assistance" section of the PR, and make sure you've read and understood everything you submit.
8. **Only real people as authors.** Every commit author and co-author must be a real person whose commit email is linked to their GitHub account. Commits authored or co-authored by bots, AI tools or other automated services aren't accepted. This keeps the contributors list accurate: it should show the individual people who actually contributed. To keep your email private, use your GitHub noreply address (GitHub → Settings → Emails).
9. **No watermarks or tool credit.** For the same reason, remove anything automated services add to credit themselves, from both your commits and the PR description: `Co-Authored-By:` lines for AI tools or bots, "Generated with …" footers, and similar. Files for AI coding tools, such as `CLAUDE.md` or a `.claude/` folder, stay out of the repo too. A check on every PR enforces rules 8 and 9.

## Bigger ideas

Open an issue that describes the problem, not a finished implementation. If the idea fits, we'll agree in the issue on how to split it into small PRs.

## Opening a PR

- Work on a branch in your fork, not on your fork's `main`, and name it `{type}/{name}` (see [Branch names](#branch-names)).
- Run `cargo fmt --all`, `cargo clippy --workspace --all-targets` and `cargo test --workspace` before you push. CI runs the same checks, and any warning fails them.
- Give the PR a title that says what it does, for example "Fix GLOBAL shown as the connected region".
- Fill in the PR template.
- PRs are squash-merged, so your commit history inside the PR doesn't need to be perfect.

## Branch names

Every branch is named `{type}/{name}`. The name says in a few words what the branch does, in lowercase with hyphens.

| Type | Use it for | Example |
| --- | --- | --- |
| `feature` | Something new in the app, or a change to how it works | `feature/queue-times` |
| `fix` | A bug fix | `fix/scroll-view-twitching` |
| `docs` | Text, such as the README or this guide | `docs/branch-names` |
| `patch` | Small upkeep that fits none of the other types, such as screenshots, dependencies or cleanup | `patch/update-screenshots` |

If a change fits more than one type, pick the one that matches the PR's title.

## Security issues

Don't report security problems in a public issue. See [SECURITY.md](SECURITY.md).

## License

Make Your Choice is licensed under the [GNU GPL v3](LICENSE). By contributing, you agree that your contribution is licensed under the same terms.
