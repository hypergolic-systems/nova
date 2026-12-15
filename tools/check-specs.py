#!/usr/bin/env python3
"""Checks Nova's specs: no leftover ceremony, rule ids resolve, relative links resolve."""
import os, re, sys, glob
root = sys.argv[1] if len(sys.argv) > 1 else '.'
os.chdir(root)
files = [f for f in glob.glob('specs/**/*.md', recursive=True) if not f.startswith('specs/superpowers/')] + ['CLAUDE.md']
bad = 0
banned = ['DEC-', 'Source:', '· Designed', '· Inherited', '· Provisional', 'decisions.md']
for f in files:
    for n, l in enumerate(open(f), 1):
        for b in banned:
            if b in l:
                print(f'{f}:{n}: banned "{b}"'); bad += 1
# rule ids
defined = set()
for f in files:
    for l in open(f):
        m = re.match(r'\*\*((?:TANK|STAGE|ENG|POW|EDIT)-\d+)\.\*\*', l)
        if m: defined.add(m.group(1))
for f in files:
    for n, l in enumerate(open(f), 1):
        for rid in re.findall(r'\b((?:TANK|STAGE|ENG|POW|EDIT)-\d+)\b', l):
            if rid not in defined:
                print(f'{f}:{n}: unknown rule id {rid}'); bad += 1
# relative links
for f in files:
    text = open(f).read()
    text = re.sub(r'```.*?```', '', text, flags=re.S)
    for m in re.finditer(r'\[[^\]]*\]\(([^)\s]+)\)', text):
        target = m.group(1)
        if re.match(r'[a-z]+:', target) or target.startswith('#'):
            continue
        path = target.split('#')[0]
        if not os.path.exists(os.path.normpath(os.path.join(os.path.dirname(f), path))):
            print(f'{f}: broken link {target}'); bad += 1
print(f'{len(defined)} rule ids defined; {bad} problem(s)')
sys.exit(1 if bad else 0)
