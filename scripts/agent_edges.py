"""Stale revisions and cancellation through a live stdio session and real engines."""
from pathlib import Path
import json, os, shutil, sys, tempfile, time
root=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(root/"examples"))

def exercise():
    with tempfile.TemporaryDirectory() as td:
        path=Path(td)
        src=path/"pair"
        shutil.copytree(root/"fixtures/pair",src)
        os.environ.update(WORKBENCH_PROJECTS=str(path),WORKBENCH_OUTPUT=str(path/"reports"))
        import client
        from client import call
        def wait(job):
            limit=time.monotonic()+120
            while job["execution"] in ("running","queued"):
                assert time.monotonic()<limit
                time.sleep(.1)
                job=call("get_job",job_id=job["data"]["job_id"])
            return job
        try:
            client.initialize()
            args=dict(path="pair",revision=call("open_project",path="pair")["revision"])
            main=call("run_checks",**args,checks=["drc"])
            second=call("run_checks",**args,checks=["drc"])
            assert wait(call("cancel_job",job_id=second["data"]["job_id"]))["execution"]=="cancelled"
            finished=wait(main)
            assert finished["assessment"]=="passed" and finished["freshness"]=="current",finished
            (src/"pair.kicad_dru").write_text("(version 1)\n")
            assert call("get_job",job_id=finished["data"]["job_id"])["freshness"]=="stale"
            assert call("get_report",path=finished["data"]["report"])["freshness"]=="stale"
            stale=wait(call("run_checks",**args,checks=["drc"]))
            assert stale["data"]["error"]=="stale_revision",stale
            print("PASS queued cancellation, stale completed job, stale report and stale resubmission")
        finally:
            client.p.stdin.close()
            client.p.wait(timeout=10)
if __name__=="__main__":exercise()
