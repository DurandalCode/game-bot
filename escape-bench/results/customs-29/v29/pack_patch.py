"""Verify the snapshot and test the patch in a clean local directory."""
import difflib,hashlib,subprocess,sys
from pathlib import Path
src=Path(sys.argv[1]).resolve()
assert src.name=='keep28'
root=Path(__file__).resolve().parent
dst=root/'patch-check'
files={line.split('  ')[1]:line.split('  ')[0] for line in (root.parent/'base.sha256').read_text().splitlines()}
new='escape-bench/src/customs_v29.rs'
changed=[]
chunks=[]
for rel in [*files,new]:
    before=b'' if rel==new else (src/rel).read_bytes()
    if rel!=new: assert hashlib.sha256(before).hexdigest()==files[rel]
    after=(root/rel).read_bytes()
    if before==after: continue
    changed.append(rel)
    original='a/'+rel if rel!=new else '/dev/null'
    chunks.append(f'diff --git a/{rel} b/{rel}\n')
    if rel==new: chunks.append('new file mode 100644\n')
    chunks.extend(difflib.unified_diff(before.decode().splitlines(True),after.decode().splitlines(True),original,'b/'+rel))
assert sorted(changed)==sorted('escape-bench/src/'+f+'.rs' for f in ['customs_v2','customs_v29','lineup','pack','lib'])
patch=root/'customs29.patch'
patch.write_bytes(''.join(chunks).encode())
for rel in changed:
    if rel==new: continue
    (dst/rel).parent.mkdir(exist_ok=True,parents=True)
    (dst/rel).write_bytes((src/rel).read_bytes())
if (dst/new).exists():
    assert (dst/new).read_text()==(root/new).read_text()
    (dst/new).unlink()
top=Path(subprocess.check_output(['git','rev-parse','--show-toplevel'],cwd=root,text=True).strip())
prefix=dst.relative_to(top).as_posix()
assert prefix=='.game-bot/pvp-final-research/v29/patch-check'
for flags in (['--check'],[]):
    subprocess.run(['git','-c','core.autocrlf=false','apply','--no-index','--whitespace=error','--directory='+prefix,*flags,str(patch)],check=True,cwd=top)
for rel in changed: assert (root/rel).read_bytes()==(dst/rel).read_bytes()
print(changed,hashlib.sha256(patch.read_bytes()).hexdigest())
