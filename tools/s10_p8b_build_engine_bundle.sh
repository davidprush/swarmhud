#!/bin/zsh -f
set -e -u -o pipefail
cd /Users/Shared/GrokProjects/swarmhud
B=runtimes/s10-engine-bundle
W=$(mktemp -d /tmp/s10eng-build.XXXXXX)
echo "build tmp $W"; date
rm -rf $B; mkdir -p $B
export UV_PYTHON_INSTALL_DIR=$W/uvpy UV_NO_CONFIG=1
nice -n 10 uv python install 3.13.18 2>&1 | tail -3
PD=$(ls -d $W/uvpy/cpython-3.13.18-macos-aarch64-none)
echo "python dir $PD"; ls $PD
$PD/bin/python3.13 -c 'import sys,ssl;print(sys.version)'
rm -rf $W/stage; mkdir -p $W/stage; cp -R $PD $W/stage/python
( cd $W/stage && COPYFILE_DISABLE=1 tar -czf - python ) > $B/s10-engine-python-3.13.18.tgz
uv pip freeze --python runtimes/mlx/venv/bin/python > $W/reqs.txt
wc -l < $W/reqs.txt
$PD/bin/python3.13 -m venv $W/dl
mkdir -p $W/wh
nice -n 10 $W/dl/bin/python -m pip download -q --only-binary=:all: --no-deps -d $W/wh -r $W/reqs.txt 2>&1 | tail -5
ls $W/wh | wc -l
( cd $W/wh && for f in *.whl; do n=$(print -r -- $f | cut -d- -f1 | tr _ - | tr A-Z a-z); print -r -- "$f $(shasum -a 256 $f | cut -d' ' -f1)"; done ) > $W/whl.txt
/usr/bin/python3 - $W/reqs.txt $W/whl.txt $W/wh/requirements-s10-engine.txt <<'PY'
import sys,re
reqs=[l.strip() for l in open(sys.argv[1]) if '==' in l]
whl=[l.split() for l in open(sys.argv[2])]
norm=lambda s: re.sub(r'[-_.]+','-',s).lower()
out=[]
for r in reqs:
    n,v=r.split('==')
    m=[h for f,h in whl if norm(f.split('-')[0])==norm(n) and f.split('-')[1]==v]
    assert len(m)==1,(r,m)
    out.append('%s==%s --hash=sha256:%s'%(n,v,m[0]))
open(sys.argv[3],'w').write('\n'.join(out)+'\n')
print('reqs_with_hashes',len(out))
PY
( cd $W/wh && COPYFILE_DISABLE=1 tar -cf - *.whl requirements-s10-engine.txt ) > $B/s10-engine-wheels.tar
S=models/hf/hub/models--mlx-community--Qwen3.5-4B-MLX-4bit/snapshots/32f3e8ecf65426fc3306969496342d504bfa13f3
: > $B/s10-engine-model.sha256
for f in $(cd $S && ls -A); do cp -cL $S/$f $B/model--$f; print -r -- "$(shasum -a 256 $B/model--$f | cut -d' ' -f1)  $f" >> $B/s10-engine-model.sha256; done
/usr/bin/python3 - $S $B/s10-engine-model.sha256 <<'PY'
import sys,os,hashlib
S=sys.argv[1]; ok=0; n=0
for l in open(sys.argv[2]):
    h,f=l.split(); n+=1
    blob=os.path.basename(os.readlink(os.path.join(S,f)))
    if len(blob)==64: ok+= blob==h
    else:
        d=open(os.path.join(S,f),'rb').read(); ok+= hashlib.sha1(b'blob %d\0'%len(d)+d).hexdigest()==blob
print('model_files_matching_hf_blob_ids=%d/%d'%(ok,n))
PY
( cd $B && shasum -a 256 s10-engine-python-3.13.18.tgz s10-engine-wheels.tar s10-engine-model.sha256 model--* ) > $W/sums
mv $W/sums $B/s10-engine-bundle.sha256
chmod 644 $B/*; chmod 755 $B
ls -la $B; du -sh $B
cat $B/s10-engine-bundle.sha256
rm -rf $W
echo BUILD_DONE; date
