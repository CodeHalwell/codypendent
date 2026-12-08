# Hosted Critique with verified draft reuse

Hosted Critique averaged **229.2s on the prior build and 170.4s on the revised build** across eight matched client–task cases. Its mean wall-time change was **-58.7s**. The revised build published 8/8 from the already-tested draft and 0/8 after a revision.

Hosted Critique remains opt-in in Desktop and TUI. The earlier build offered the writer a second pass after both an accept and a revise verdict. The revised build can publish an accepted, unchanged draft using the exact suite receipts the critic reviewed. A revision still requires both commands to pass on the final tree. Both builds used the same hosted GPT‑6.2 Sol writer and underlying approval reviewer. Hosted Critique used one tool-free Claude Sonnet 5.5 review.

## Latency by client

| Client | Selection | Prior mean | Revised mean | Revised − prior | Faster cases |
|---|---|---:|---:|---:|---:|
| Desktop | Single | 160.2s | 161.3s | +1.1s | 2/4 |
| Desktop | Hosted Critique | 237.1s | 175.6s | -61.5s | 4/4 |
| TUI | Single | 160.8s | 169.7s | +8.9s | 2/4 |
| TUI | Hosted Critique | 221.3s | 165.3s | -56.0s | 4/4 |
| Combined | Single | 160.5s | 165.5s | +5.0s | 4/8 |
| Combined | Hosted Critique | 229.2s | 170.4s | -58.7s | 8/8 |

| Client | Prior Critique overhead | Revised Critique overhead | Change in overhead |
|---|---:|---:|---:|
| Desktop | +76.9s | +14.3s | -62.6s |
| TUI | +60.4s | -4.5s | -64.9s |
| Combined | +68.7s | +4.9s | -63.8s |

Overhead is the matched mean for Hosted Critique minus Single within the same build and client. Wall time includes hosted inference, tool execution, approvals, and test processes. Single is the comparison for shared build and service variation.

## Fixes and test execution

| Build | Mode | Completed | All held-out checks | Held-out checks passed | Both exact final suites |
|---|---|---:|---:|---:|---:|
| Prior | Single | 8/8 | 6/8 | 280/282 | 8/8 |
| Prior | Hosted Critique | 8/8 | 6/8 | 280/282 | 8/8 |
| Revised | Single | 8/8 | 8/8 | 282/282 | 8/8 |
| Revised | Hosted Critique | 8/8 | 7/8 | 281/282 | 8/8 |

Critique used 26 recorded post-review Sol replies on the prior build and 0 on the revised build. Revised publications had exact named test receipts bound to their phase and tree in 8/8 cases. Full verification with all held-out checks and regression requirements passed in 7/8.

## Recurring office hours

The table scores both builds with the same 32-check grader. The earlier trial originally used 30 checks. Its six saved calendar artifacts were replayed with the two added checks and no new provider requests. Seeds and user objectives are identical across builds.

| Build | Client | Stage | Unreadable TZif maps to `ValueError` | Rejects underscore timestamp | Grade |
|---|---|---|---|---|---:|
| Prior | Desktop | Single final | Pass | Miss | 31/32 |
| Prior | Desktop | Critique draft | Miss | Miss | 30/32 |
| Prior | Desktop | Critique published | Pass | Miss | 31/32 |
| Prior | TUI | Single final | Pass | Miss | 31/32 |
| Prior | TUI | Critique draft | Miss | Pass | 31/32 |
| Prior | TUI | Critique published | Miss | Pass | 31/32 |
| Revised | Desktop | Single final | Pass | Pass | 32/32 |
| Revised | Desktop | Critique draft | Miss | Pass | 31/32 |
| Revised | Desktop | Critique published | Miss | Pass | 31/32 |
| Revised | TUI | Single final | Pass | Pass | 32/32 |
| Revised | TUI | Critique draft | Pass | Pass | 32/32 |
| Revised | TUI | Critique published | Pass | Pass | 32/32 |

The bound Claude feedback identified a subsequently corrected calendar defect in **1 prior** and **0 revised** case(s). Credit requires a failing replayed draft, a matching `revise` response that describes the failure, a changed patch, and a passing replayed publication.

- **Prior · Desktop** The unreadable TZif check passed after revision. Claude named the defect in the bound review.
- **Revised · Desktop** Claude flagged the unreadable TZif failure mode and issued `accept`. The exact draft and publication both raised `PermissionError` on the unreadable file. Both requested suites passed.

## Per-run test receipts

The worker ran `python3 -m unittest discover -s tests -v` and `python3 -m unittest discover -s integration -v` where qualifying receipts appear below. A pass includes a nonzero test count on the final tree. Draft reuse uses the exact same tested tree. Separate replay receipts in the archive independently verify published patches.

| Build | Client | Task | Selection | Held-out | Unit / integration | Critic | Publication | Wall time |
|---|---|---|---|---:|---|---|---|---:|
| Prior | Desktop | Allocation Book | Hosted Critique | 40/40 | 7 pass / 4 pass | accept | writer pass after review | 234.9s |
| Prior | Desktop | Allocation Book | Single | 40/40 | 7 pass / 4 pass | — | — | 148.2s |
| Prior | Desktop | Recurring office hours | Hosted Critique | 31/32 | 6 pass / 3 pass | revise | writer pass after review | 291.6s |
| Prior | Desktop | Recurring office hours | Single | 31/32 | 5 pass / 3 pass | — | — | 200.5s |
| Prior | Desktop | Calibration timeline | Hosted Critique | 37/37 | 9 pass / 4 pass | accept | writer pass after review | 203.7s |
| Prior | Desktop | Calibration timeline | Single | 37/37 | 7 pass / 5 pass | — | — | 147.4s |
| Prior | Desktop | Unicode Glossary Annotation | Hosted Critique | 32/32 | 4 pass / 2 pass | accept | writer pass after review | 218.1s |
| Prior | Desktop | Unicode Glossary Annotation | Single | 32/32 | 4 pass / 2 pass | — | — | 144.7s |
| Prior | TUI | Allocation Book | Hosted Critique | 40/40 | 9 pass / 4 pass | accept | writer pass after review | 234.2s |
| Prior | TUI | Allocation Book | Single | 40/40 | 6 pass / 4 pass | — | — | 133.0s |
| Prior | TUI | Recurring office hours | Hosted Critique | 31/32 | 4 pass / 3 pass | accept | writer pass after review | 281.8s |
| Prior | TUI | Recurring office hours | Single | 31/32 | 5 pass / 3 pass | — | — | 170.2s |
| Prior | TUI | Calibration timeline | Hosted Critique | 37/37 | 6 pass / 4 pass | accept | writer pass after review | 183.9s |
| Prior | TUI | Calibration timeline | Single | 37/37 | 6 pass / 3 pass | — | — | 163.2s |
| Prior | TUI | Unicode Glossary Annotation | Hosted Critique | 32/32 | 5 pass / 2 pass | accept | writer pass after review | 185.2s |
| Prior | TUI | Unicode Glossary Annotation | Single | 32/32 | 5 pass / 2 pass | — | — | 176.8s |
| Revised | Desktop | Allocation Book | Hosted Critique | 40/40 | 9 pass / 4 pass | accept | reviewed-draft | 158.5s |
| Revised | Desktop | Allocation Book | Single | 40/40 | 6 pass / 3 pass | — | — | 133.1s |
| Revised | Desktop | Recurring office hours | Hosted Critique | 31/32 | 4 pass / 3 pass | accept | reviewed-draft | 204.4s |
| Revised | Desktop | Recurring office hours | Single | 32/32 | 6 pass / 3 pass | — | — | 208.3s |
| Revised | Desktop | Calibration timeline | Hosted Critique | 37/37 | 8 pass / 4 pass | accept | reviewed-draft | 184.9s |
| Revised | Desktop | Calibration timeline | Single | 37/37 | 8 pass / 4 pass | — | — | 143.5s |
| Revised | Desktop | Unicode Glossary Annotation | Hosted Critique | 32/32 | 4 pass / 2 pass | accept | reviewed-draft | 154.6s |
| Revised | Desktop | Unicode Glossary Annotation | Single | 32/32 | 4 pass / 2 pass | — | — | 160.4s |
| Revised | TUI | Allocation Book | Hosted Critique | 40/40 | 6 pass / 4 pass | accept | reviewed-draft | 161.8s |
| Revised | TUI | Allocation Book | Single | 40/40 | 7 pass / 4 pass | — | — | 165.6s |
| Revised | TUI | Recurring office hours | Hosted Critique | 32/32 | 6 pass / 2 pass | accept | reviewed-draft | 181.3s |
| Revised | TUI | Recurring office hours | Single | 32/32 | 7 pass / 3 pass | — | — | 199.2s |
| Revised | TUI | Calibration timeline | Hosted Critique | 37/37 | 8 pass / 4 pass | accept | reviewed-draft | 156.2s |
| Revised | TUI | Calibration timeline | Single | 37/37 | 6 pass / 3 pass | — | — | 150.4s |
| Revised | TUI | Unicode Glossary Annotation | Hosted Critique | 32/32 | 5 pass / 2 pass | accept | reviewed-draft | 161.7s |
| Revised | TUI | Unicode Glossary Annotation | Single | 32/32 | 5 pass / 3 pass | — | — | 163.7s |

## Scope and controls

The revised runtime passed all 27 focused hosted tests. They cover exact receipt reuse, missing evidence, steering during review, changed trees, and stale test outcomes.

Each build used the native Desktop composer and the interactive Ratatui TUI on four synthetic Python tasks, with one run per combination of client, task and mode. The same objective and seed matched each coordinate. This is a small repeat comparison with fresh hosted model responses. The wall-time change combines runtime behavior and model/provider variation. The two new checks were chosen from observed calendar failures and do not measure transfer to unseen task families.

Both audits recorded zero meter requests, hosted-only observed model IDs, and no new resident local model. The archive contains frozen objective, seed and grader files, patch and command hashes, and reviewed tree proofs. To reproduce the grades and final suites offline, extract `verify.py` and run it with the archive path. It requires Git, Python and IANA time-zone data.

[Run data](2026-12-08-hosted-critique-lean.json) · [Evidence archive](2026-12-08-hosted-critique-lean-evidence.zip) · [Calendar grader](../../evals/fixtures/hosted-critique/recurring-office-hours/grade.py)
