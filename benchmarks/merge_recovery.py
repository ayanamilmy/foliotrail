"""Use only a disposable profile. Abruptly terminate the child after its first checkpoint."""
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile

exe = Path(sys.argv[1]).resolve()
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    env = dict(os.environ, FOLIOTRAIL_PROFILE=str(root/"profile"))
    def run(*args, success=True):
        p = subprocess.run([exe,*args],env=env,cwd=root,capture_output=True,timeout=60)
        assert (p.returncode == 0) == success, (p.returncode,p.stderr)
        return p.stdout
    a,b,dst = (root/n for n in ("A","B","目标"))
    for src in (a,b):
        src.mkdir()
        (src/"demo").write_bytes(b"old")
    plan = root/"plan.json"
    run("plan",plan,dst,a,b)
    digest = hashlib.sha256(plan.read_bytes()).hexdigest()
    f=b/"demo"
    stat=f.stat()
    f.write_bytes(b"NEW")
    os.utime(f,ns=(stat.st_atime_ns,stat.st_mtime_ns))
    run("apply",plan,digest,success=False)
    assert not dst.exists()
    (a/"big").write_bytes(b"A"*(64*1024*1024))
    plan=root/"next.json"
    run("plan",plan,dst,a,b)
    digest=hashlib.sha256(plan.read_bytes()).hexdigest()
    blocked = root/"not-a-directory"
    blocked.write_bytes(b"no journal")
    env["FOLIOTRAIL_PROFILE"]=str(blocked)
    run("apply",plan,digest,success=False)
    assert not dst.exists(), "published despite unavailable journal"
    env["FOLIOTRAIL_PROFILE"]=str(root/"profile")
    p=subprocess.Popen([exe,"apply",plan,digest],cwd=root,env=env,stderr=subprocess.PIPE)
    try:
        for line in p.stderr:
            if line.startswith(b"checkpoint ") and b" 0/" not in line:
                p.kill()
                break
        assert p.wait(timeout=10)!=0
    finally:
        if p.poll() is None:
            p.kill()
            p.wait()
    stage,=root.glob(".foliotrail-part-*")
    assert not dst.exists() and (stage/"big").stat().st_size>=16*1024*1024
    print(run("apply",plan,digest,stage).decode())
    assert (dst/"demo").read_bytes()==b"old"
    assert (dst/"demo (2)").read_bytes()==b"NEW"
    run("verify",plan)
    run("index","a.json",a)
    run("index","b.json",dst)
    print(run("refresh","fresh.json","a.json",a).decode())
    run("refresh","wrong.json","a.json",b,success=False)
    assert (root/"a.json").read_bytes()==(root/"fresh.json").read_bytes()
    assert b"verified" in run("audit","a.json","b.json")
    (dst/"demo").write_bytes(b"bad")
    run("verify",plan,success=False)
    run("audit","a.json","b.json",success=False)
    assert b"demo" in run("find","demo","a.json","b.json")
    print("merge, tamper rejection, process kill, resume, audit and search passed")
