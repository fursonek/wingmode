import json, sys, re
p = sys.argv[1]
t = json.load(open(p + '/tokens.json', encoding='utf-8'))
themes = [th['id'] for th in t['color']['themes']]; first = themes[0]
def val(tok, th):
    v = tok['value']; v = v if isinstance(v, str) else v.get(th, v[first])
    return re.sub(r'^\{(.+)\}$', r'var(--\1)', v)
out = ['/* Wingmode — generated from tokens.json */']
for i, th in enumerate(themes):
    sel = f':root, [data-theme="{th}"]' if i == 0 else f'[data-theme="{th}"]'
    lines = [f'  --{k["name"]}: {val(k, th)};' for k in t['color']['tokens'] + t['shadow']['tokens']]
    out.append(sel + ' {\n' + '\n'.join(lines) + '\n}')
lines = []
for fam in ('spacing', 'radius', 'stroke', 'size'):
    lines += [f'  --{k["name"]}: {k["value"]};' for k in t[fam]['tokens']]
lines += [f'  --font-{k}: {s};' for k, s in t['type']['families'].items()]
out.append(':root {\n' + '\n'.join(lines) + '\n}')
for g in t['type']['groups']:
    for s in g['styles']:
        fam = s.get('family', g['family'])
        d = [f'font-family: var(--font-{fam})', f'font-size: {s["fontSize"]}', f'line-height: {s["lineHeight"]}', f'font-weight: {s["fontWeight"]}']
        if 'letterSpacing' in s: d.append(f'letter-spacing: {s["letterSpacing"]}')
        out.append(f'.{s["name"]} {{ ' + '; '.join(d) + '; }')
for f in t['type']['fonts']:
    out.append(f'@font-face {{ font-family: "{f["family"]}"; src: url("{f["file"]}") format("woff2"); font-weight: {f["weight"]}; font-style: normal; font-display: swap; }}')
open(p + '/tokens.css', 'w', encoding='utf-8').write('\n'.join(out) + '\n')
