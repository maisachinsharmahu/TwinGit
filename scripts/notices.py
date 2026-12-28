"""Writes THIRD-PARTY.md: every crate in the program, its license and the license texts."""
import json, pathlib, subprocess
run = lambda *a: subprocess.run(a, capture_output=True, text=True, check=True).stdout
used = set()
for t in ('aarch64-apple-darwin', 'x86_64-apple-darwin'):
    used |= {tuple(l.split()[:2]) for l in run('cargo', 'tree', '--target', t, '-e', 'normal', '--prefix', 'none', '--format', '{p}').splitlines() if l.strip()}
pk = sorted((p for p in json.loads(run('cargo', 'metadata', '--format-version', '1'))['packages'] if (p['name'], 'v' + p['version']) in used and p['name'] != 'twingit'), key=lambda p: p['name'])
out, texts = ['# Third-party work', '', 'TwinGit stands on these. Thank you to everyone who made them. Fonts: Geist and Geist Mono, SIL Open Font License 1.1, see `ui/fonts/Geist-OFL.txt`.', '', 'Written by `python3 scripts/notices.py`.', '', '| Crate | License |', '|---|---|'], {}
for p in pk:
    out.append(f"| [{p['name']}]({p['repository'] or 'https://crates.io/crates/' + p['name']}) {p['version']} | {p['license'] or 'see its text'} |")
    for f in sorted(pathlib.Path(p['manifest_path']).parent.iterdir()):
        if f.is_file() and f.name.upper().startswith(('LICENSE', 'LICENCE', 'COPYING', 'NOTICE', 'COPYRIGHT', 'UNLICENSE')): texts.setdefault(f.read_text(errors='replace').strip(), []).append(p['name'])
out += ['', '## The license texts', '']
for t, n in texts.items(): out += [f"### {', '.join(dict.fromkeys(n))}", '', '````', t, '````', '']
pathlib.Path('THIRD-PARTY.md').write_text('\n'.join(out)); print(len(pk), 'crates', len(texts), 'texts')
