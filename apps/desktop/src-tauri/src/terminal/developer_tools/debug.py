import bdb
import collections
import json
import os
import operator
import re
import reprlib
import sys
import tokenize

root = os.getcwd()
entry = os.path.realpath(sys.argv[1])
points = json.loads(sys.argv[2])
options = json.loads(sys.argv[3])
sys.path[:0] = [os.path.dirname(entry), root]
sys.argv = [entry, *options.get("args", [])]
report = sys.stdout
control = sys.stdin
sys.stdin = open(os.devnull, "r")
secret = ("secret", "token", "password", "key", "cookie", "authorization", "credential")


def display(name, value):
    if any(field in name.lower() for field in secret):
        return "[hidden]"
    if type(value) in (str, int, bool, float, type(None)):
        return reprlib.repr(value)
    if type(value) in (tuple, dict, list, bytes, set):
        return f"{type(value).__name__} ({len(value)})"
    return f"<{type(value).__name__}>"


operations = {"==": operator.eq, "!=": operator.ne, ">": operator.gt,
              "<": operator.lt, ">=": operator.ge, "<=": operator.le,
              "+": operator.add, "-": operator.sub, "*": operator.mul,
              "/": operator.truediv, "%": operator.mod}


def evaluate(expr, frame):
    match = re.fullmatch(r"([a-zA-Z_]\w*)(?:\s*(==|!=|>=|<=|[><+*/%-])\s*(.+))?", expr)
    if not match:
        raise ValueError()
    name, op, raw = match.groups()
    if any(field in name.lower() for field in secret):
        raise ValueError()
    value = frame.f_locals[name]
    if type(value) not in (int, float, bool, str, type(None)):
        raise ValueError()
    if not op:
        return value
    right = json.loads(raw)
    if type(right) not in (int, float, bool, str, type(None)):
        raise ValueError()
    if op in "+-*/%" and (type(value) not in (int, float) or type(right) not in (int, float)):
        raise ValueError()
    return operations[op](value, right)


def watch(expr, frame):
    try:
        return reprlib.repr(evaluate(expr, frame))
    except Exception:
        return "[unavailable]"


def project(frame):
    name = frame.f_code.co_filename
    return not name.startswith("<") and os.path.realpath(name).startswith(root + os.sep)


def describe(frame):
    values = list(frame.f_locals.items())
    return dict(path=os.path.relpath(frame.f_code.co_filename, root),
                line=frame.f_lineno, name=frame.f_code.co_name[:90],
                watches=[dict(name=e, value=watch(e, frame)) for e in options["watches"]],
                variables=[dict(name=k[:90], value=display(k, v))
                           for k, v in values[:50] if isinstance(k, str) and not k.startswith("__")])


class Debug(bdb.Bdb):
    initial = True

    def should_pause(self, frame):
        if self.initial:
            self.initial = False
            if options.get("skipEntry") and frame.f_lineno not in points:
                return False
        path = self.canonic(frame.f_code.co_filename)
        condition = conditions.get(path, {}).get(str(frame.f_lineno))
        if not condition:
            return True
        try:
            return bool(evaluate(condition, frame))
        except Exception:
            print("Condition unavailable. Paused for inspection.", file=report, flush=True)
            return True

    def user_line(self, frame):
        if not project(frame):
            self.set_return(frame)
            return
        if not self.should_pause(frame):
            self.set_continue()
            return
        frames = collections.deque(maxlen=16)
        for item, _ in self.get_stack(frame, None)[0]:
            if project(item):
                frames.appendleft(describe(item))
        print("\n@@CODY@@" + json.dumps(dict(frames=list(frames))), file=report, flush=True)
        action = control.readline().strip()
        if action == "continue":
            self.set_continue()
        elif action == "next":
            self.set_next(frame)
        elif action == "into":
            self.set_step()
        elif action == "out":
            self.set_return(frame)
        else:
            self.set_quit()


debug = Debug()
conditions = {}


def breakpoints(file, lines, guards):
    conditions[debug.canonic(file)] = guards
    for line in lines:
        error = debug.set_break(file, line)
        if error:
            raise ValueError(error)


breakpoints(entry, points, options["conditions"])
for module in options.get("modules", []):
    breakpoints(os.path.realpath(module["path"]), module["lines"], module.get("conditions", {}))
with tokenize.open(entry) as source:
    code = compile(source.read(), entry, "exec")
debug.run(code, dict(__name__="__main__", __file__=entry, __package__=None))
