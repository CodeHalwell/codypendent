"""Collect Python timings for the current project in memory, without writing profile files."""
import cProfile
import json
import os
import pstats
import sys
import tokenize

root = os.getcwd()
entry = os.path.realpath(sys.argv[1])
sys.argv = [entry, *json.loads(sys.argv[2])]
sys.path[:0] = [os.path.dirname(entry), root]
output = sys.stdout


def report(profiler):
    rows = []
    for (file, line, name), (_, calls, own, total, _) in pstats.Stats(profiler).stats.items():
        if not os.path.isabs(file) or line < 1:
            continue
        location = os.path.realpath(file)
        if not location.startswith(root + os.sep):
            continue
        path = os.path.relpath(location, root)
        if "site-packages" in path.split(os.sep):
            continue
        rows.append(dict(name=name[:128], path=path, line=line, count=calls,
                         own=own * 1000, total=total * 1000))
    rows.sort(key=lambda row: row["own"], reverse=True)
    result = dict(rows=rows[:120], truncated=len(rows) > 120)
    print("\n@@CODY_PROFILE@@" + json.dumps(result), file=output, flush=True)


with tokenize.open(entry) as source:
    code = compile(source.read(), entry, "exec")
profile = cProfile.Profile()
try:
    profile.runctx(code, dict(__name__="__main__", __file__=entry, __package__=None), None)
finally:
    report(profile)
