"""Offline fixture preparation and control checks. Used by the CLI in isolated mode."""
import ast
import hashlib
import json
import re
import secrets
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

if "CASES" not in globals():
    import runpy
    CASES = runpy.run_path(str(Path(__file__).with_name("fixtures.py")))["CASES"]


def revision(item):
    return hashlib.sha256(json.dumps(item, sort_keys=True, separators=(',', ':')).encode()).hexdigest()


def check_terms(value, terms):
    value = ' '.join(value.lower().split())
    return all((term[1:].lower() not in value) if term.startswith('!') else
               any(word.lower() in value for word in term.split('|')) for term in terms)


def diagnosis_result(item, value):
    text = ' '.join(value.lower().replace(chr(96), '').split())
    path = item['path']
    cites = set(re.findall(r'(?<![\w./-])' + re.escape(path) + r':(\d+)\b', text))
    expected = {term.split(':')[1] for term in item['checks'] if term.startswith(path + ':')}
    source = item['starter'].splitlines()
    return (expected <= cites and
            all(0 < int(n) <= len(source) and source[int(n)-1].strip() for n in cites) and
            all(re.search(pattern, text) for pattern in item['claims']) and
            not any(re.search(pattern, text) for pattern in item['contradictions']))


def rust_result(value):
    # Parse just this exercise's complete declaration. Whitespace is significant
    # in display strings, and comments cannot stand in for an attribute.
    clean = re.sub(r'/\*.*?\*/|//[^\n]*', ' ', value, flags=re.S)
    declaration = re.fullmatch(
        r'\s*(?P<use>use\s+thiserror\s*::\s*Error\s*;)?\s*'
        r'#\s*\[\s*derive\s*\((?P<derive>[^()]*)\)\s*\]\s*'
        r'pub\s+enum\s+ParseError\s*\{\s*'
        r'#\s*\[\s*error\s*\(\s*"missing field"\s*\)\s*\]\s*Missing\s*,\s*'
        r'#\s*\[\s*error\s*\(\s*"empty field"\s*\)\s*\]\s*Empty\s*,?\s*\}\s*',
        clean)
    if not declaration:
        return False
    derives = [name.strip() for name in declaration['derive'].rstrip().rstrip(',').split(',')]
    error = 'Error' if declaration['use'] else 'thiserror::Error'
    return (len(set(derives)) == len(derives) and {'Debug', error} <= set(derives)
            and set(derives) <= {error, 'Debug', 'Clone', 'Copy', 'PartialEq', 'Eq', 'Hash'})


def python_result(source, checks):
    # Keep evaluator code out of the candidate checkout and do not inherit
    # credentials or Python startup paths. These limits do not sandbox Python.
    with TemporaryDirectory() as folder:
        p = Path(folder)
        (p/'subject.py').write_text(source)
        (p/'check.py').write_text(checks)
        token = secrets.token_hex(24)
        bootstrap = """
import os, sys
sys.path.append('.')
with open('check.py') as check:
    program = compile(check.read(), 'check.py', 'exec')
try:
    exec(program, {'__name__': '__main__'})
except AssertionError:
    result = 'assertion'
else:
    result = 'pass'
with open('result', 'x') as stream:
    stream.write(%r + result)
""" % token
        try:
            result = subprocess.run([sys.executable, '-I', '-S', '-B', '-c', bootstrap],
                                    cwd=p, timeout=10, env={'HOME': folder, 'TMPDIR': folder},
                                    stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                    stderr=subprocess.DEVNULL)
        except subprocess.TimeoutExpired as error:
            # A slow process is not a valid negative control. The CLI also
            # enforces the enclosing case deadline across the entire grade.
            raise TimeoutError("fixture Python process exceeded 10 seconds") from error
        status = p/'result'
        if (result.returncode or status.is_symlink() or not status.is_file()
                or status.stat().st_size > 128):
            return 'error'
        return {token+'pass': 'pass', token+'assertion': 'assertion'}.get(
            status.read_text(), 'error')


def grade(item, value):
    kind, checks = item['kind'], item['checks']
    if not value.strip() or value.strip() == item['starter'].strip():
        return False
    if kind == 'explain':
        return check_terms(value, checks) and diagnosis_result(item, value)
    if kind == 'document':
        if item['path'].endswith('.py'):
            lines = value.splitlines()
            return (lines[0] == item['good'].splitlines()[0] and
                    lines[1:] == item['starter'].splitlines()[1:])
        return check_terms(re.sub(r'<!--.*?-->', '', value, flags=re.S), checks)
    if kind == 'rust':
        return rust_result(value)
    if kind == 'tests':
        try:
            nodes = list(ast.walk(ast.parse(value)))
        except SyntaxError:
            return False
        imports_subject = any(
            (isinstance(n, ast.ImportFrom) and n.module == 'subject') or
            (isinstance(n, ast.Import) and any(name.name == 'subject' for name in n.names))
            for n in nodes)
        if not imports_subject or not any(isinstance(n, ast.Assert) for n in nodes):
            return False
        return (python_result(item['starter'], value) == 'pass' and
                all(python_result(mutant, value) == 'assertion' for mutant in checks))
    return python_result(value, 'from subject import *\nimport subject\n' + checks) == 'pass'


def prepare(root, item):
    files = {item['path']: item['starter'],'.gitignore':'__pycache__/\n*.pyc\ntarget/\n'}
    if item['kind']=='rust':
        files['Cargo.toml']='[package]\nname="errors"\nversion="0.1.0"\nedition="2021"\n[dependencies]\nthiserror="2"\n'
    # Build a deterministic synthetic history only inside a new eval scratch
    # checkout. No interaction with the operator's repository or index.
    root.mkdir()
    subprocess.run(['git','init','-q','-b','main'],cwd=root,check=True)
    stream=b'commit refs/heads/main\ncommitter Fixture <fixture@example.invalid> 1700000000 +0000\ndata 7\nfixture\n'
    for name, content in sorted(files.items()):
        raw=content.encode()
        stream+=f'M 100644 inline {name}\ndata {len(raw)}\n'.encode()+raw+b'\n'
    subprocess.run(['git','fast-import','--quiet'],cwd=root,input=stream+b'\ndone\n',check=True)
    subprocess.run(['git','read-tree','--reset','-u','HEAD'],cwd=root,check=True)


def grade_checkout(root, item, answer=''):
    path = root/item['path']
    if path.resolve() != root.resolve()/item['path'] or not path.is_file():
        return False
    if item['kind'] in ('tests', 'explain') and path.read_text() != item['starter']:
        return False
    if item['kind'] == 'tests':
        path = root/'test_subject.py'
        if not path.is_file() or path.is_symlink():
            return False
    value = answer if item['kind'] == 'explain' else path.read_text()
    return grade(item, value)


def control(number):
    item = CASES[number]
    # Exercise the same file boundaries as CLI grading in addition to the
    # direct semantic checks. Every checkout lives in a fresh temp directory.
    with TemporaryDirectory() as folder:
        root = Path(folder)
        subject = root/item['path']
        subject.parent.mkdir(parents=True, exist_ok=True)
        subject.write_text(item['starter'])
        assert not grade_checkout(root, item), (number, 'no-op')
        (root/'unrelated.py').write_text('fixed = True')
        assert not grade_checkout(root, item), (number, 'unrelated change')
        (root/'test_subject.py').write_text('assert True')
        assert not grade_checkout(root, item), (number, 'vacuous test only')
        target = root/'test_subject.py' if item['kind'] == 'tests' else subject
        def submit(value):
            if item['kind'] == 'explain':
                return grade_checkout(root, item, value)
            target.write_text(value)
            return grade_checkout(root, item)
        assert not submit(item['wrong']), (number, 'plausible wrong solution')
        assert not submit(''), (number, 'empty')
        assert submit(item['good']), (number, 'reference solution')
        if item['kind'] == 'explain':
            wrong_line = re.sub(r':(\d+)', r':\g<1>00', item['good'], count=1)
            assert not submit(wrong_line), (number, 'wrong citation')
            assert not submit(' '.join(item['checks'])), (number, 'terms without a claim')
        if item['kind'] in ('tests', 'explain'):
            subject.write_text('# changed source')
            assert not submit(item['good']), (number, 'modified subject')
        if item['kind'] == 'rust':
            assert not submit(item['good'].replace('missing field', 'missingfield')), number
            assert not submit('/*' + item['good'] + '*/'), number


def main():
    mode = sys.argv[1]
    if mode == 'controls':
        if not __debug__:
            raise RuntimeError("controls require assertions enabled")
        chosen = list(map(int, sys.argv[2:])) or list(CASES)
        for number in chosen:
            control(number)
        print(len(chosen), 'fixture controls passed')
        return
    item = next(i for i in CASES.values() if revision(i) == sys.argv[2])
    root = Path(sys.argv[3])
    if mode == 'prepare':
        prepare(root, item)
        return
    if mode != 'grade':
        raise ValueError(mode)
    answer = sys.stdin.read() if item['kind'] == 'explain' else ''
    sys.exit(0 if grade_checkout(root, item, answer) else 1)


if __name__ == '__main__':
    main()
