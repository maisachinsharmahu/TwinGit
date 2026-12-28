<p align="center"><img src="Resources/icon.png" width="120" alt=""></p>
<h1 align="center">TwinGit</h1>
<p align="center">A spare copy of everything you have on GitHub, encrypted, in storage you own.<br>For Mac, in Rust. Free and open source.</p>

If GitHub closes your account tonight, you lose nothing. Every hour, day, week or month, at the time you choose, TwinGit fetches what is new from all your accounts, encrypts it on your Mac, and saves it to a disk, a folder or your Google Drive.

<img src="docs/app.webp" alt="The Overview of TwinGit: accounts on the left, the vault in the middle, the places on the right, and one commit map below">

<sub>The picture shows an invented person.</sub>

## Install
**[Download for Apple chips](https://github.com/maisachinsharmahu/TwinGit/releases/latest/download/TwinGit-Apple-chip.dmg)** (M1 and newer) · **[Download for Intel](https://github.com/maisachinsharmahu/TwinGit/releases/latest/download/TwinGit-Intel.dmg)** · macOS 13 or newer

1. Open the file and drag TwinGit to Applications.
2. Open it once. macOS says it cannot check the app, because it is not notarized by Apple yet.
3. Go to **System Settings → Privacy & Security**, scroll down and click **Open Anyway**. You do this only once.

After an update macOS asks once for your Mac password, because TwinGit reads its own entry in the Keychain. Choose **Always Allow**.

> **Version 0.1 is young.** A real account with 110 repositories was backed up twice and the vault checked whole. Google Drive is tested with a stand-in, not yet over months of real use. Keep your other copies until you have tried a restore yourself.

More at [twingit.sachinsharma.dev](https://twingit.sachinsharma.dev).

## What it saves
- **Code:** every branch, tag and commit, private and public, and the wiki
- **What GitHub throws away:** commits lost to a force-push, deleted branches, deleted repositories
- **The talk:** issues, pull requests, comments, reviews, labels, milestones
- **Releases** with their files
- **A second copy on GitHub, if you want one:** private copies of your own repositories in another account of yours, with all branches and tags. Actions are off there. It is the only account TwinGit writes to
- **What GitHub never had:** `.env` files, uncommitted changes, branches and stashes you never pushed

Your forks and the repositories others share with you are included; both can be switched off. No copy of your code stays on your Mac: each run asks GitHub only for what is new, adds it to the vault, and keeps nothing but the list of commits.

It cannot save the values of Actions secrets, because GitHub gives them to nobody. It notes their names. Git LFS files and gists are planned, not there yet.

## What it shows
- **One commit map for all your accounts**, for every year, made from your own backup. It is still there when an account is not.
- **Your repositories like in a git client:** commits, branches, and what was lost on GitHub and saved here

## What it promises
- **It never deletes because GitHub did.**
- **Only you can read it.** The encryption is that of [restic](https://restic.net). There is no server of ours.
- **Your phone holds the key.** Scan one picture with Google Authenticator. On a new Mac, show its export to the camera and the backup opens.
- **You are never locked in.** `restic` opens the backup with your recovery key, without TwinGit.
- **It proves itself.** With every run it brings one repository back out of the backup and has git check it.
- **It only reads the accounts it backs up.** It never changes anything there, asks one question after another, and waits when GitHub says so.

## Without TwinGit
```sh
export RESTIC_PASSWORD="your recovery key, with the dashes"
restic -r "/Volumes/Disk/TwinGit vault" restore latest --target back
```
From Google Drive: download the folder `TwinGit vault` first.

## Build it
```sh
git clone https://github.com/maisachinsharmahu/TwinGit && cd TwinGit
bash scripts/build_app.sh && open dist/TwinGit.app
```
GitHub needs no setup: accounts signed in with [gh](https://cli.github.com) are offered, and without `gh` TwinGit fetches the official build for the sign-in. For Google Drive make your own client ID and put it into `.env`; `.env.example` shows how.

## Try and test
```sh
cargo test                                   # RESTIC=/path/to/restic also checks against restic itself
cargo test real_github -- --ignored          # against the real GitHub, without an account
TWINGIT_DEMO=1 cargo run                   # the window with an invented person
```

## Where things are
| | |
|---|---|
| `src/mirror.rs` | the git copy that never forgets |
| `src/github.rs`, `src/shelf.rs` | GitHub, and what the Mac knows about each repository |
| `src/pack.rs`, `src/mirror.rs` | fetching only the news, without the old files here |
| `src/vault.rs`, `src/folder.rs`, `src/drive.rs` | the encrypted vault and its places |
| `src/gh.rs` | the sign-in through GitHub's own tool |
| `src/key.rs`, `src/phone.rs`, `src/camera.rs` | the recovery key, on the phone and back |
| `src/story.rs` | the commit map and the commit list |
| `src/desk.rs` | what is only on this Mac |
| `src/run.rs`, `src/schedule.rs`, `src/daily.rs` | one round, when it is due, and how macOS starts it |
| `art/` | the logo and the pieces, made in Blender |
| `src/window.rs`, `ui/` | the window |

Not connected with GitHub, Google or the Git project. Apache License 2.0. Fonts: Geist and Geist Mono, SIL Open Font License.

Made by [Sachin Sharma](https://sachinsharma.dev).
