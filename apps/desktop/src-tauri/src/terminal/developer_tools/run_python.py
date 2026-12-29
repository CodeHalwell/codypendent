import collections
import dis
import importlib.util
import json
import os
import sys
import tokenize
import types
import unittest

entry, name, coverage, runner = sys.argv[1:]
sys.path[:0] = [os.getcwd(), os.path.dirname(os.path.abspath(entry))]
hits = collections.defaultdict(set)
root = os.getcwd() + os.sep


def trace(frame, event, arg):
    path = frame.f_code.co_filename
    if not path.startswith(root) or "site-packages" in path:
        return None
    if event == "line":
        hits[path].add(frame.f_lineno)
    return trace


def lines(code):
    found = {line for _, line in dis.findlinestarts(code) if line and line > 0}
    for child in code.co_consts:
        if isinstance(child, types.CodeType):
            found.update(lines(child))
    return found


def summary():
    for path, executed in list(hits.items())[:64]:
        if not os.path.isfile(path) or os.path.getsize(path) > 512 * 1024:
            continue
        with tokenize.open(path) as source:
            possible = lines(compile(source.read(), path, "exec"))
        if possible:
            ratio = 100 * len(possible & executed) / len(possible)
            print(f"{os.path.relpath(path)}   {ratio:.1f}%   ({len(executed & possible)}/{len(possible)} executable lines)")


def run():
    if runner == "pytest":
        import pytest
        test = entry + ("::" + name.replace(".", "::") if name else "")
        return int(pytest.main(["-q", test]))
    spec = importlib.util.spec_from_file_location("workbench_tests", entry)
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    loader = unittest.defaultTestLoader
    suite = loader.loadTestsFromName(name, module) if name else loader.loadTestsFromModule(module)
    if not suite.countTestCases():
        raise ValueError("No tests matched")
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    if result.testsRun == len(result.skipped):
        raise ValueError("All selected tests were skipped")
    return 0 if result.wasSuccessful() else 1


if coverage == "yes":
    sys.settrace(trace)
try:
    status = run()
finally:
    if coverage == "yes":
        sys.settrace(None)
        print("\nLine coverage")
        summary()
sys.exit(status)
