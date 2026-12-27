---
name: gh-event-wait
description: Wait for a github.com pull request's CI checks, reviews, comments, or merge without polling it yourself, using `gh event listen` with a polling fallback. Use whenever you would run `gh run watch`, `gh pr checks --watch`, or loop over `gh pr view`. Not for Forgejo (use forgejo-create-pr's wait-for-ci.sh).
---

# Wait for a GitHub Pull Request

Start [scripts/wait-pr.sh](scripts/wait-pr.sh) as one background Bash command (`run_in_background`) and end the turn; its exit wakes this session.
Do not poll the PR yourself while it runs.

```bash
~/.claude/skills/gh-event-wait/scripts/wait-pr.sh <pr-url> <timeout-seconds> [--until checks|merge|review]
```

| `--until`          | Waits for                                          |
| ------------------ | -------------------------------------------------- |
| `checks` (default) | every check to finish                              |
| `merge`            | the PR to be merged or closed                      |
| `review`           | a new review or PR comment after the script starts |

| Exit | Meaning                                  | Next                                                           |
| ---- | ---------------------------------------- | -------------------------------------------------------------- |
| 0    | checks passed, or new review activity    | continue                                                       |
| 1    | a check failed or was cancelled          | `gh pr checks <url>`, then `gh run view <run-id> --log-failed` |
| 2    | usage error, or the PR could not be read | relay the message                                              |
| 3    | merged or closed (stdout says which)     | continue or stop accordingly                                   |
| 8    | timeout                                  | report what is still pending                                   |

Limits:

- A repository with no CI never satisfies `--until checks`; it ends at the timeout.
- Right after a push, GitHub may not have registered every check yet, so confirm the checks you expect are listed.
- Scope is GitHub only. `gh event listen` covers github.com; on other `gh` hosts, on an old `gh`, or on an account without the preview, the script prints `gh event listen unavailable` on stderr and polls.
  Forgejo waits stay with the `forgejo-create-pr` skill's `wait-for-ci.sh`.

## Why events instead of polling

- `gh event listen` waits for PR changes instead of polling in a loop ([GitHub changelog](https://github.blog/changelog/2026-11-18-wait-for-pull-request-events-with-github-cli/#:~:text=wait%20for%20a%20pull%20request%20to%20change%20with%20a%20single%20command)); it is a preview behind a [waitlist](https://docs.github.com/en/integrations/how-tos/using-github-event-streams#:~:text=Event%20subscriptions%20are%20not%20enabled%20for%20this%20account).
- Subscriptions [expire after 24 hours](https://docs.github.com/en/integrations/how-tos/using-github-event-streams#:~:text=Subscriptions%20expire%2024%20hours%20after).
- Polling spends the rate limit, which is [5,000 GraphQL points per hour per user](https://docs.github.com/en/graphql/overview/rate-limits-and-query-limits-for-the-graphql-api#:~:text=5%2C000%20points%20per%20hour%20per%20user).
- The idea came from [a post by hiraoku](https://x.com/2020_hira/status/2136985071739691429) (`gh event listen` over `gh run watch` for agents); the shape, a cheap shell watcher that wakes the agent only on change, from [a post by Nao](https://x.com/nao_1000ri/status/2136735098427109857).
- Flags, event types, and delivery caveats: `gh event listen --help`.
