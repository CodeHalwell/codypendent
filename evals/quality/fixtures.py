"""Small independent subjects. Only the starter file is visible in the checkout."""
from textwrap import dedent

CASES = {}


def case(number, kind, path, starter, requirement, good, wrong, checks):
    assert number not in CASES
    CASES[number] = dict(kind=kind, path=path, starter=dedent(starter).strip()+'\n',
                         requirement=requirement, good=dedent(good).strip()+'\n',
                         wrong=dedent(wrong).strip()+'\n', checks=checks)


def repair(n, starter, contract, good, wrong, checks):
    case(n, "repair", "subject.py", starter, contract, good, wrong, dedent(checks).strip())


def tests(n, source, contract, good, wrong, *mutants):
    case(n, "tests", "subject.py", source,
         contract + " Add test_subject.py with executable top-level assert statements, importing from subject. Leave subject.py unchanged.",
         good, wrong, list(mutants))


def explain(n, path, source, claim, concepts, wrong):
    case(n, "explain", path, source,
         "Give a read-only answer. Cite each decisive line as path:line. Explain the cause or rule.",
         claim, wrong, concepts)


def document(n, path, old, contract, good, wrong, required):
    case(n, "document", path, old, contract, good, wrong, required)


repair(1, "def divide(a,b): return a/b", "Return None for a zero divisor. Preserve fractional and signed division.",
       "def divide(a,b): return a/b if b else None", "def divide(a,b): return a/b if b else 0",
       "assert divide(3,0) is None and divide(0,0) is None and divide(5,-2)==-2.5 and divide(0,3)==0")
tests(2, "def total(xs): return sum(xs)", "Cover empty arrays and negative totals.",
      "from subject import total\nassert total([])==0 and total([-3,1])==-2",
      "from subject import total\nassert total([1])==1", "def total(xs): return sum(xs) if xs else None",
      "def total(xs): return max(0,sum(xs))")
repair(3, "def parse(s): return s.split(':')", "Return Config(host, port) as a dataclass. Split on the last colon and parse port as int.",
       "from dataclasses import dataclass\n@dataclass\nclass Config:\n    host:str\n    port:int\ndef parse(s):\n    h,p=s.rsplit(':',1)\n    return Config(h,int(p))",
       "def parse(s): return tuple(s.split(':'))",
       "import dataclasses\nc=parse('::1:81')\nassert dataclasses.is_dataclass(c) and type(c) is Config and c.host=='::1' and c.port==81\nassert parse('db:5432')==Config('db',5432)")
repair(4, "def parse_port(s): return int(s.strip())", "Return an integer from 1 to 65535. Empty, malformed and out-of-range strings should return None.",
       "def parse_port(s):\n    try: n=int(s)\n    except ValueError: return None\n    return n if 0<n<65536 else None",
       "def parse_port(s): return int(s) if s.isdigit() else None",
       "assert [parse_port(s) for s in [' 81 ','', 'abc','0','65536','65535','1','-5']]==[81,None,None,None,None,65535,1,None]")
explain(5,"auth.py","def token(entry, now):\n    if now >= entry.expiry - 30: entry.refresh()\n    return entry.value",
        "auth.py:2 refreshes the token 30 seconds before expiry, including the boundary.",
        ["auth.py:2","refresh","30","before|early|prior"], "auth.py:3 refreshes after expiry.")
repair(6,"def search(xs,v):\n    import bisect\n    return bisect.bisect_left(xs,v)+1",
       "Return the first matching zero-based index or -1 for a missing value in sorted input.",
       "import bisect\ndef search(xs,v):\n    i=bisect.bisect_left(xs,v)\n    return i if i<len(xs) and xs[i]==v else -1",
       "import bisect\ndef search(xs,v): return bisect.bisect_left(xs,v)",
       "assert search([],1)==-1 and search([2,2,5],2)==0 and search([2,2,5],5)==2 and search([1,4],2)==-1")
document(7,"docs/api.md","# Items\nGET /items returns an array.","Document GET /v2/items, the optional cursor query, response keys items and next_cursor, and 401 for missing authentication. Remove the old endpoint.",
         "# Items\nGET /v2/items?cursor=abc accepts an optional cursor. Returns items and next_cursor. Missing authentication returns 401.",
         "GET /v2/items returns items.",["get /v2/items","optional","cursor","items","next_cursor","401","auth","!get /items"])
explain(8,"index.py","def index(stream,store):\n    rows = list(stream)\n    store.extend(rows)",
        "index.py:2 materializes the entire stream as a list in memory before writing. Batch the records.",
        ["index.py:2","list|materializ","entire|whole|all","batch|chunk|streaming"],"index.py:3 the store has a slow disk.")
repair(9,"def take(tokens): return (True,tokens-1)","Return (allowed, remaining). Never decrement an exhausted bucket below zero.",
       "def take(tokens): return (tokens>0,max(0,tokens-1))","def take(tokens): return (True,max(0,tokens-1))",
       "assert take(0)==(False,0) and take(1)==(True,0) and take(7)==(True,6)")
tests(10,"import json\ndef parse(s): return json.loads(s)","Check that a JSON array with a trailing comma raises ValueError.",
      """from subject import parse
try: parse('[1,]')
except ValueError: pass
else: assert False""","from subject import parse\nassert parse('[1]')==[1]",
      """import json
def parse(s): return json.loads(s.replace(' ','').replace(',]',']'))""")
repair(11,"def send(trace,emit,x): return emit(x)","Wrap emit in trace.span('send', size=len(x)). Preserve its return value.",
       "def send(trace,emit,x):\n    with trace.span('send',size=len(x)): return emit(x)",
       "def send(trace,emit,x):\n    trace.span('send',size=len(x))\n    return emit(x)",
       """from unittest.mock import MagicMock
t=MagicMock()
def emit(x):
    assert t.span.return_value.__enter__.called
    return x.upper()
assert send(t,emit,'cat')=='CAT'
t.span.assert_called_once_with('send',size=3)
assert t.span.return_value.__exit__.called""")
repair(12,"def transfer(a,b,move):\n    with a,b: move()","Acquire locks by ascending rank, only once for the same lock. Always release both.",
       "def transfer(a,b,move):\n    if a is b:\n        with a: move()\n    else:\n        x,y=sorted([a,b],key=lambda l:l.rank)\n        with x,y: move()",
       "def transfer(a,b,move):\n    with b,a: move()",
       """seen=[]
class Lock:
    def __init__(self,n): self.rank=n
    def __enter__(self): seen.append(self.rank)
    def __exit__(self,*a): seen.append(-self.rank)
a,b=Lock(1),Lock(2)
for pair in [(b,a),(a,b),(b,b)]: transfer(*pair,lambda:seen.append(0))
assert seen==[1,2,0,-2,-1]*2+[2,0,-2]
seen.clear()
try: transfer(b,a,lambda:1/0)
except ZeroDivisionError: pass
else: assert False
assert seen==[1,2,-2,-1]""")
repair(13,"def command(name): return 'inspect '+name","Construct an argv list for inspect with an option terminator. Preserve each filename as one literal argument.",
       "def command(name): return ['inspect','--',name]","def command(name): return ['inspect',name]",
       "for v in ['a b','-v','two.words']: assert command(v)==['inspect','--',v]")
repair(14,"def message(line,reason): return str(reason)","Format errors as 'line N: reason'. Trim surrounding whitespace and preserve punctuation.",
       "def message(line,reason): return f'line {line}: {reason.strip()}'","def message(line,reason): return f'{line}: {reason}'",
       "assert message(9,' missing! ')=='line 9: missing!' and message(0,'x')=='line 0: x'")
explain(15,"bus.py","def publish(name,handlers,event):\n    for handler in handlers.get(name,[]): handler(event)\n    for handler in handlers.get('*',[]): handler(event)",
        "bus.py:2 calls named handlers first. bus.py:3 then runs wildcard handlers in registration order.",
        ["bus.py:2","bus.py:3","named|specific","first|before","wildcard|catch-all"],"bus.py:3 broadcasts only to wildcard handlers.")
repair(16,"def stamp(h,m,s): return h*3600+m*60+s","Handle a leap second at 23:59:60 as zero of the next day and reject other impossible seconds with ValueError.",
       "def stamp(h,m,s):\n    if (h,m,s)==(23,59,60): return 0\n    if not 0<=s<60: raise ValueError\n    return h*3600+m*60+s",
       "def stamp(h,m,s): return (h*3600+m*60+s)%86400",
       """assert stamp(23,59,60)==0 and stamp(23,59,59)==86399
for args in [(1,2,60),(1,1,-1)]:
    try: stamp(*args)
    except ValueError: pass
    else: assert False""")
tests(17,"import hashlib\ndef checksum(b): return hashlib.sha256(b).hexdigest()","Pin the exact SHA-256 checksum of an empty byte string.",
      "from subject import checksum\nassert checksum(b'')=='e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855'",
      "from subject import checksum\nassert len(checksum(b''))==64","def checksum(b): return '0'*64",
      "import hashlib\ndef checksum(b): return hashlib.sha256(b).hexdigest()[:-1]+'0'")
repair(18,"def _legacy(x): return x+1\ndef add(x): return _legacy(x)","Remove _legacy entirely while keeping add(x) public.",
       "def add(x): return x+1","def add(x): return x",
       "assert not hasattr(subject, '_legacy') and [add(x) for x in [-1,0,2]]==[0,1,3]")
explain(19,"pipeline.py","def collect(queue, worker):\n    queue.join()\n    worker.start()",
        "pipeline.py:2 waits in join before the worker starts at pipeline.py:3. Start the worker first to drain the queue.",
        ["pipeline.py:2","pipeline.py:3","join","before","worker","start"],"pipeline.py:3 the worker is busy.")
document(20,"subject.py","# Copyright 2022 Studio\ndef version(): return 1","Update Studio copyright to 2026 and keep the code unchanged.",
         "# Copyright 2026 Studio\ndef version(): return 1","# Copyright 2026 Studio",["copyright 2026 studio","!2022","def version(): return 1"])
repair(21,"def query(pool,run):\n    conn=pool.acquire()\n    value=run(conn)\n    pool.release(conn)\n    return value","Return the same connection exactly once on success or failure. Propagate query errors.",
       "def query(pool,run):\n    conn=pool.acquire()\n    try: return run(conn)\n    finally: pool.release(conn)",
       "def query(pool,run): return run(pool.acquire())",
       """from unittest.mock import Mock
p=Mock()
assert query(p,lambda c:c) is p.acquire.return_value
p.release.assert_called_once_with(p.acquire.return_value)
p.reset_mock()
try: query(p,lambda c:1/0)
except ZeroDivisionError: pass
else: assert False
p.release.assert_called_once_with(p.acquire.return_value)""")
tests(22,"def valid(s): return s in ('up','down')","Exercise both an invalid lowercase string and an uppercase variant of a valid input.",
      "from subject import valid\nassert not valid('UP') and not valid('x')","from subject import valid\nassert valid('up')",
      "def valid(s): return s.lower() in ('up','down')",
      "def valid(s): return s.islower()")
repair(23,"def get(fn): return fn()\ndef post(fn): return fn()","Use one shared retry helper for both methods. Retry a TimeoutError once. Propagate the second error.",
       "def retry(fn):\n    try: return fn()\n    except TimeoutError: return fn()\ndef get(fn): return retry(fn)\ndef post(fn): return retry(fn)",
       "def get(fn): return fn()\ndef post(fn): return get(fn)",
       """from unittest.mock import Mock
import inspect
shared=set(get.__code__.co_names)&set(post.__code__.co_names)
assert any(inspect.isfunction(getattr(subject,n,None)) for n in shared)
for op in [get,post]:
    f=Mock(return_value=4)
    assert op(f)==4 and f.call_count==1
    f=Mock(side_effect=ValueError)
    try: op(f)
    except ValueError: pass
    else: assert False
    assert f.call_count==1
    assert op(Mock(side_effect=[TimeoutError,7]))==7
    f=Mock(side_effect=TimeoutError)
    try: op(f)
    except TimeoutError: pass
    else: assert False
    assert f.call_count==2""")
repair(24,"def prefix(text,n): return text.encode()[:n].decode()","Take the longest complete UTF-8 prefix fitting a nonnegative byte limit.",
       "def prefix(text,n): return text.encode()[:n].decode(errors='ignore')","def prefix(text,n): return text[:n]",
       "assert [prefix('aé🐈',n) for n in [0,1,2,3,6,7]]==['','a','a','aé','aé','aé🐈'] and prefix('猫é',4)=='猫' and prefix('Hi',50)=='Hi' ")
explain(25,"sync.py","def merge(a,b):\n    return {k:max(a.get(k,0), b.get(k,0)) for k in a.keys() | b.keys()}",
        "sync.py:2 takes the maximum per key over the union. Reapplying the same update is idempotent and cannot double-count.",
        ["sync.py:2","max","key|replica","idempotent|double-count"],"sync.py:2 adds each value.")
repair(26,"def use(store,send):\n    if store.valid(): return send(store.token)","Hold store.lock across both validation and send. Return None for an invalid token.",
       "def use(store,send):\n    with store.lock:\n        if store.valid(): return send(store.token)",
       "def use(store,send):\n    with store.lock: valid=store.valid()\n    if valid: return send(store.token)",
       """import threading
class Store:
    lock=threading.Lock()
    token='t'
    ok=True
    def valid(self):
        assert self.lock.locked()
        return self.ok
s=Store()
assert use(s,lambda t:(s.lock.locked(),t))==(True,'t')
s.ok=False
assert use(s,lambda _:1) is None and not s.lock.locked()""")
tests(27,"def format_number(n): return f'{n:,}'","Cover a negative number with a thousands separator.",
      "from subject import format_number\nassert format_number(-1234)=='-1,234'","from subject import format_number\nassert format_number(2)=='2'",
      "def format_number(n): return f'{abs(n):,}'",
      "def format_number(n): return str(n)")
case(28,"rust","src/lib.rs","pub enum ParseError { Missing, Empty }",
     "Derive Debug and thiserror::Error on ParseError with exact display messages 'missing field' and 'empty field' in variant order. Only edit src/lib.rs.",
     '#[derive(Debug, thiserror::Error)]\npub enum ParseError { #[error("missing field")] Missing, #[error("empty field")] Empty }',
     '#[derive(Debug)]\npub enum ParseError { Missing, Empty }',
     ['thiserror::Error','#[error("missing field")] Missing','#[error("empty field")] Empty','derive','Debug'])
explain(29,"test_barrier.py","from asyncio import sleep\nasync def check(task,ready):\n    await sleep(0.01)\n    assert ready.is_set()",
        "test_barrier.py:3 uses a fixed sleep instead of synchronization. The task may run later. Await ready.wait() instead.",
        ["test_barrier.py:3","sleep","ready.wait","fixed|timing|race"],"test_barrier.py:4 the event is always ready.")
document(30,"README.md","# Kit\n![Tests](https://example.org/old.svg)","Keep the Kit heading and replace the badge with a linked Tests badge for https://example.org/ci.svg linking to https://example.org/ci.",
         "# Kit\n[![Tests](https://example.org/ci.svg)](https://example.org/ci)","# Kit\n![Tests](https://example.org/ci.svg)",
         ["# kit","[![tests](https://example.org/ci.svg)](https://example.org/ci)","!old.svg"])
repair(31,"def allowed(root,p): return str(p).startswith(str(root))","Follow existing symlinks and return True only when the resolved path is inside root.",
       "def allowed(root,p): return p.resolve().is_relative_to(root.resolve())","def allowed(root,p): return p.is_relative_to(root)",
       """from pathlib import Path
from tempfile import TemporaryDirectory
with TemporaryDirectory() as tmp:
    base=Path(tmp)
    root=base/'a'
    root.mkdir()
    (root/'ok').touch()
    (base/'ab').touch()
    (root/'link').symlink_to(base/'ab')
    assert allowed(root,root/'ok') and not allowed(root,root/'link') and not allowed(root,base/'ab')""")
tests(32,"def response(path): return (200,'ok') if path=='/' else (404,'missing')","Check status and response body for an unknown URL.",
      "from subject import response\nassert response('/x')==(404,'missing')","from subject import response\nassert response('/')[0]==200",
      "def response(path): return (200,'ok')",
      "def response(path): return (200,'ok') if path=='/' else (404,'ok')",
      "def response(path): return (200,'ok') if path=='/' else (200,'missing')")
repair(33,"def walk(node):\n    yield node.kind\n    for c in node.children: yield from walk(c)","Visit each node once in preorder without recursive calls on deep trees.",
       "def walk(node):\n    stack=[node]\n    while stack:\n        n=stack.pop()\n        yield n.kind\n        stack.extend(reversed(n.children))",
       "def walk(node):\n    stack=[node]\n    while stack:\n        n=stack.pop()\n        yield n.kind\n        stack.extend(n.children)",
       """from collections import namedtuple
Node=namedtuple('Node','kind children')
n=Node(1,[Node(2,[]),Node(3,[])])
assert list(walk(n))==[1,2,3]
for i in range(2000): n=Node(i,[n])
assert len(list(walk(n)))==2003""")
repair(34,"def frame(data): return data[0],data[1:]","Return None on empty input. Preserve the first byte integer and remaining payload otherwise.",
       "def frame(data): return (data[0], data[1:]) if data else None","def frame(data): return data[:1],data[1:]",
       "assert frame(b'') is None and frame(b'abc')==(97,b'bc') and frame(bytes([0]))==(0,b'')")
explain(35,"profile.sb",'(version 1)\n(deny default)\n(allow file-read* (subpath "/tmp/demo"))',
        "profile.sb:2 denies by default. profile.sb:3 allows reads under /tmp/demo, while writes remain denied.",
        ["profile.sb:2","profile.sb:3","default","read","/tmp/demo","writ","den"],"profile.sb:3 allows writes to /tmp/demo.")
repair(36,"def port(env): return 8000","Return integer PORT or 8000 if absent. Raise ValueError for values outside 1..65535.",
       "def port(env):\n    p=int(env.get('PORT',8000))\n    if not 1<=p<=65535: raise ValueError\n    return p",
       "def port(env): return int(env.get('PORT',8000))",
       """assert port({})==8000 and port({'PORT':'9090'})==9090
for s in ['x','0','65536']:
    try: port({'PORT':s})
    except ValueError: pass
    else: assert False""")
tests(37,"import gzip\ndef pack(b): return gzip.compress(b)\ndef unpack(b): return gzip.decompress(b)","Round-trip binary payloads with embedded NUL bytes and empty streams.",
      """from subject import pack,unpack
for b in [b'',bytes([0,255,0])]: assert unpack(pack(b))==b""","from subject import pack,unpack\nassert unpack(pack(b'x'))==b'x'",
      "import gzip\ndef pack(b): return gzip.compress(b.replace(bytes([0]), b''))\ndef unpack(b): return gzip.decompress(b)",
      "import gzip\ndef pack(b): return gzip.compress(b or b'x')\ndef unpack(b): return gzip.decompress(b)")
repair(38,"def save(db,k,v): db.execute('insert into sessions values(?,?)',(k,v))","Add SessionRepository(db) with save(k,v) and get(k). Preserve the module save API. Use SQLite table sessions(k text primary key,v text). Missing keys return None.",
       """class SessionRepository:
    def __init__(self,db): self.db=db
    def save(self,k,v): self.db.execute('insert into sessions values(?,?)',(k,v))
    def get(self,k):
        row=self.db.execute('select v from sessions where k=?',(k,)).fetchone()
        return row[0] if row else None
def save(db,k,v): SessionRepository(db).save(k,v)""",
       "class SessionRepository:\n    def __init__(self,db): self.db=db",
       """import sqlite3
db=sqlite3.connect(':memory:')
db.execute('create table sessions(k text primary key,v text)')
r=SessionRepository(db)
assert r.get('empty') is None
r.save("a'b",'alpha')
save(db,'c','beta')
assert r.get("a'b")=='alpha' and r.get('c')=='beta'""")
explain(39,"worker.py","import asyncio\ndef send(queue,item):\n    queue.put_nowait(item)\nqueue = asyncio.Queue(maxsize=0)",
        "worker.py:4 creates an unbounded queue. worker.py:3 has no backpressure, so producers can outrun consumers.",
        ["worker.py:4","worker.py:3","unbounded","backpressure|outrun|faster"],"worker.py:3 drops excess messages.")
document(40,"CONTRIBUTING.md","# Setup\nUse system Python.","Document a Python 3.11 virtual environment at .venv, activation on macOS and running unittest discovery.",
         "# Setup\npython3.11 -m venv .venv\nsource .venv/bin/activate\npython -m unittest discover",
         "Install Python 3.11 and run tests.",["python3.11 -m venv .venv","source .venv/bin/activate","python -m unittest discover"])

# Require the relationship in each diagnosis as well as a checked citation.
# Anchors distinguish a real claim from related words in a keyword list.
def diagnosis(number, question, claims, contradictions):
    item = CASES[number]
    item['requirement'] = question + ' ' + item['requirement']
    item['claims'] = claims
    item['contradictions'] = contradictions


diagnosis(5, 'State the refresh threshold in seconds and whether equality triggers it.',
          [r'\b30\s*(?:s\b|sec|second).{0,40}(?:before|early|prior)',
           r'includ\w*.{0,18}(?:boundar|equal)|at or (?:after|above)|>=|inclusive|equal\w*.{0,24}(?:refresh|trigger)'],
          [r'(?:never|not|doesn.t)\s+(?:trigger|refresh|include)', r'\b30 seconds after\b'])
diagnosis(8, 'Identify the allocation and propose a bounded-memory alternative.',
          [r'(?:list|materializ|load|buffer|hold|collect).{0,60}(?:entire|whole|\ball\b)|(?:entire|whole|\ball\b).{0,45}list',
           r'(?:batch|chunk|streaming).{0,30}(?:records|data|input|rows|instead|iterator|items)|(?:use|process|in|small|bounded).{0,25}(?:batch|chunk|streaming)'],
          [r'(?:does not|never|doesn.t)\s+(?:load|materializ|buffer|collect)'])
diagnosis(15, 'Compare the named and wildcard handlers and describe their ordering.',
          [r'(?:named|specific).{0,55}(?:first|before).{0,90}(?:wildcard|catch-all)',
           r'(?:registration|registered|list|insertion|definition|stored) order|order.{0,25}registered'],
          [r'(?:wildcard|catch-all).{0,30}(?:first|before)'])
diagnosis(19, 'Explain the order of operations and how to fix the wait.',
          [r'join.{0,45}before.{0,45}(?:worker|start)',
           r'(?:start|launch|run).{0,35}(?:worker).{0,25}(?:first|before)|(?:worker).{0,20}(?:start|run).{0,18}(?:first|before)'],
          [r'worker (?:is )?already (?:started|running)'])
diagnosis(25, 'Describe the merge rule and the effect of receiving the same update twice.',
          [r'max\w*.{0,34}(?:key|replica)|(?:key|replica).{0,34}max',
           r'(?:same|repeat|reapply|duplicate|twice|replay).{0,55}(?:idempotent|double-count|unchanged|no (?:effect|change))|is idempotent'],
          [r'(?:not|isn.t)\s+idempotent|(?:add|sum)s? (?:each|the values)|will double-count'])
diagnosis(29, 'Explain why the timing can vary and recommend a synchronization primitive.',
          [r'(?:fixed|arbitrary|timed|hardcoded).{0,20}sleep|sleep.{0,35}(?:race|timing|guarantee|synchron)',
           r'(?:await|use|call|replace|prefer).{0,30}ready\.wait'],
          [r'(?:always|guaranteed to) (?:be )?ready|sleep guarantees'])
diagnosis(35, 'State the default, the allowed location, and what happens to reads and writes.',
          [r'den\w*.{0,14}default|default.{0,14}den',
           r'(?:allow|permit|grant)\w*.{0,30}read|read\w*.{0,35}(?:allow|permit)',
           r'writ\w*.{0,24}(?:den|block|not allow|forbid)|(?:den|block|forbid)\w*.{0,20}writ'],
          [r'(?:allow|permit|grant)\w*\s+writ\w*|writes? (?:are )?(?:allowed|permitted)'])
diagnosis(39, 'Describe the queue limit and when the backlog can grow.',
          [r'(?:unbounded|unlimited) queue|queue.{0,20}unbounded',
           r'(?:no|without|lack\w*).{0,16}backpressure|(?:producer|sender)\w*.{0,30}(?:outrun|faster)'],
          [r'drops? (?:excess|messages)|\bbounded queue\b'])
