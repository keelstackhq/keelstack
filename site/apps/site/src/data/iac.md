This page takes an AI agent to the right guide for a project's infrastructure and secrets. They live as code in one file per project, `projects/<name>/sync.toml`, in one private repo (the control-plane repo). The tool is `hoist sync`.

## For you

Start an agent on your computer, best in the control-plane repo, and say what you want in one line:

```text
Read https://keelstack.dev/iac and add acme/shop.
```

```text
Read https://keelstack.dev/iac and give acme/shop an R2 bucket for uploads.
```

```text
Read https://keelstack.dev/iac and show me what belongs to no project.
```

The agent changes the file and opens a pull request. You merge it, and run the one or two commands that the agent gives you. Only you can write to your accounts.

## For the agent

Do these steps in order. Do not ask what you can find out.

### 1. Find the two repos

- **The control-plane repo** has `projects/<name>/sync.toml` files. If you are not in it, ask the owner where it is, and work there.
- **The project** is the repo that the owner names. If the owner names none and you are in a project's repo, take that one (`git remote get-url origin`).
- **There is no control-plane repo yet:** offer to make one. After a yes, run `gh repo create <owner>/control-plane --private --clone`. It must be private.

### 2. Pick the task

| The owner wants                                                    | Do this                                                                                                                                                                  |
| ------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| a project added, or the project has no `sync.toml`                 | follow [Add a project](/docs/add-project/) from start to end                                                                                                             |
| something new or changed: a bucket, database, queue, app or secret | edit the project's `sync.toml`, then follow [Add a project](/docs/add-project/) from step 3, for this change only                                                        |
| a new value for a secret                                           | change no file; give the owner `hoist -C projects/<name> sync rotate <NAME>`                                                                                             |
| to see what exists, or what is missing                             | read `INVENTORY.md` in the control-plane repo and give its date. If that is old, ask the owner to run `hoist sync overview --write`; you cannot read Cloudflare                                                                                                  |
| something removed                                                  | remove the entry from the file. hoist never deletes a resource: name the ones that the owner can delete. `hoist sync apply --prune` deletes only secrets that hoist sent |

If the owner gives no task, add the project when it has no `sync.toml`. Otherwise run `hoist -C projects/<name> sync plan` and report what differs.

Every field and type: [Infrastructure and secrets](/docs/infra/).

### 3. Rules for every task

- Never read, print or ask for a secret value. The files hold names only.
- Never run `hoist sync apply` or `hoist sync rotate`, even if hoist lets you. They are the owner's.
- Never use the owner's `cf` sign-in. What you cannot read is `unknown`, not missing.
- The rules in the control-plane repo win over this page, also about the `gh` sign-in.

### 4. Finish

Open a pull request, unless no file changed. Then give the owner the exact commands to run after the merge, with real names and in the right order ([step 7](/docs/add-project/#7-give-the-owner-the-commands)).
