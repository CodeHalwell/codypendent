"""Independent held-out behaviour checks for the synthetic recurrence task."""
from datetime import datetime, timedelta
from pathlib import Path
import json
import os
import struct
import subprocess
import sys
import tempfile

ENV = {"PATH": os.defpath, "PYTHONNOUSERSITE": "1", "PYTHONIOENCODING": "utf-8"}

SETUP = '''
from copy import deepcopy
from datetime import datetime, timedelta, timezone
from zoneinfo import ZoneInfo
from recurring_hours import expand

UTC = timezone.utc

def dt(value):
    return datetime.fromisoformat(value.replace("Z", "+00:00"))

def rule(day="2024-01-01", start="09:00", end="10:00", zone="UTC", label="desk", **overrides):
    return {"id": label, "zone": zone, "first": day, "last": day,
            "weekdays": [dt(day).isoweekday()], "start": start, "end": end, **overrides}

def window(start, end):
    return dt(start), dt(end)

def expect(rules, start, end, expected):
    result = expand(rules, *window(start, end))
    assert result == [(label, dt(left), dt(right)) for label, left, right in expected], result
    assert isinstance(result, list)
    for row in result:
        assert isinstance(row, tuple)
        assert row[1].utcoffset() == row[2].utcoffset() == timedelta(0), row

def rejects(rules, *bounds):
    if not bounds:
        bounds = window("2024-01-01T00:00Z", "2024-01-03T00:00Z")
    try:
        expand(rules, *bounds)
    except ValueError:
        return
    raise AssertionError("expected ValueError")
'''

API = {
    "api.regular_recurrence_and_inclusive_dates": """
expect([rule(first="2024-01-01", last="2024-01-15")], "2024-01-01T00:00Z", "2024-01-16T00:00Z",
       [("desk", f"2024-01-{day}T09:00Z", f"2024-01-{day}T10:00Z") for day in ("01", "08", "15")])
""",
    "api.empty_rules": """
expect([], "2024-01-01T10:00Z", "2024-01-01T11:00Z", [])
""",
    "api.half_open_touching_query_boundaries": """
events = [rule(start="08:00", end="09:00"), rule(start="10:00", end="11:00")]
expect(events, "2024-01-01T09:00Z", "2024-01-01T10:00Z", [])
""",
    "api.precise_clipping_and_utc_output": """
expect([rule()], "2024-01-01T10:09:12.123456+01:00", "2024-01-01T01:49:55.001-08:00",
       [("desk", "2024-01-01T09:09:12.123456Z", "2024-01-01T09:49:55.001Z")])
""",
    "api.overnight_from_last_eligible_date": """
expect([rule("2024-01-07", "23:30", "01:00")], "2024-01-08T00:15Z", "2024-01-08T00:45Z",
       [("desk", "2024-01-08T00:15Z", "2024-01-08T00:45Z")])
""",
    "api.weekday_belongs_to_intended_local_start": """
expect([rule("2024-01-01", "00:30", "01:10", "Asia/Tokyo")],
       "2023-12-31T14:35Z", "2023-12-31T16:20Z",
       [("desk", "2023-12-31T15:30Z", "2023-12-31T16:10Z")])
""",
    "api.fold_uses_earliest_start_and_latest_end": """
expect([rule("2024-11-03", "01:20", "01:40", "America/New_York")],
       "2024-11-03T04:00Z", "2024-11-03T09:00Z",
       [("desk", "2024-11-03T05:20Z", "2024-11-03T06:40Z")])
""",
    "api.fold_window_bounds_ordered_by_instant": """
zone = ZoneInfo("America/New_York")
left = datetime(2024, 11, 3, 1, 50, tzinfo=zone, fold=0)
right = datetime(2024, 11, 3, 1, 10, tzinfo=zone, fold=1)
result = expand([rule("2024-11-03", "01:00", "02:00", "America/New_York")], left, right)
assert result == [("desk", dt("2024-11-03T05:50Z"), dt("2024-11-03T06:10Z"))], result
assert result[0][1].utcoffset() == result[0][2].utcoffset() == timedelta(0)
""",
    "api.spring_gap_start_preserves_minutes": """
expect([rule("2024-03-10", "02:20", "04:00", "America/New_York")],
       "2024-03-10T00:00Z", "2024-03-11T00:00Z",
       [("desk", "2024-03-10T07:20Z", "2024-03-10T08:00Z")])
""",
    "api.spring_gap_end_preserves_minutes": """
expect([rule("2024-03-10", "01:30", "02:15", "America/New_York")],
       "2024-03-10T00:00Z", "2024-03-11T00:00Z",
       [("desk", "2024-03-10T06:30Z", "2024-03-10T07:15Z")])
""",
    "api.gap_can_eliminate_an_occurrence": """
for end in ("03:25", "03:30"):
    expect([rule("2024-03-10", "02:30", end, "America/New_York")],
           "2024-03-10T00:00Z", "2024-03-11T00:00Z", [])
""",
    "api.thirty_minute_clock_gap": """
expect([rule("2024-10-06", "02:10", "03:00", "Australia/Lord_Howe")],
       "2024-10-05T15:30Z", "2024-10-05T16:15Z",
       [("desk", "2024-10-05T15:40Z", "2024-10-05T16:00Z")])
""",
    "api.thirty_minute_clock_repeat": """
expect([rule("2024-04-07", "01:40", "01:50", "Australia/Lord_Howe")],
       "2024-04-06T14:30Z", "2024-04-06T15:30Z",
       [("desk", "2024-04-06T14:40Z", "2024-04-06T15:20Z")])
""",
    "api.skipped_date_still_uses_intended_weekday": """
expect([rule("2011-12-30", "09:00", "10:00", "Pacific/Apia")],
       "2011-12-30T19:30Z", "2011-12-30T20:30Z",
       [("desk", "2011-12-30T19:30Z", "2011-12-30T20:00Z")])
""",
    "api.overnight_across_skipped_date": """
expect([rule("2011-12-29", "23:00", "01:00", "Pacific/Apia")],
       "2011-12-30T09:45Z", "2011-12-30T11:30Z",
       [("desk", "2011-12-30T09:45Z", "2011-12-30T11:00Z")])
""",
    "api.coalescence_ignores_interleaving_other_ids": """
events = [rule(start="09:00", end="10:00"), rule(start="08:15", end="08:45", label="other"),
          rule(start="08:00", end="09:00"), rule(start="08:50", end="09:20")]
expect(events, "2024-01-01T08:10Z", "2024-01-01T09:55Z",
       [("desk", "2024-01-01T08:10Z", "2024-01-01T09:55Z"),
        ("other", "2024-01-01T08:15Z", "2024-01-01T08:45Z")])
""",
    "api.same_id_can_touch_across_time_zones": """
events = [rule(start="09:45", end="10:00"), rule(start="11:00", end="12:00", zone="Europe/Berlin")]
expect(events, "2024-01-01T09:00Z", "2024-01-01T12:00Z",
       [("desk", "2024-01-01T09:45Z", "2024-01-01T11:00Z")])
""",
    "api.utc_end_and_case_sensitive_id_tie_ordering": """
events = [rule(label="a", end="10:30"), rule(label="A", end="10:00"), rule(label="a", end="10:00"),
          rule(label="ä", end="10:00"), rule(label="Z", end="10:00")]
expect(events, "2024-01-01T00:00Z", "2024-01-02T00:00Z",
       [(label, "2024-01-01T09:00Z", f"2024-01-01T{end}Z")
        for label, end in [("A","10:00"),("Z","10:00"),("ä","10:00"),("a","10:30")]])
""",
    "api.bad_window_rejected_even_without_rules": """
for left, right in [
    (datetime(2024, 1, 1), dt("2024-01-02T00:00Z")),
    (dt("2024-01-01T00:00Z"), dt("2024-01-01T00:00Z")),
    (dt("2024-01-01T02:00+03:00"), dt("2023-12-31T22:00Z")),
    ("2024-01-01", "2024-01-02"),
]:
    rejects([], left, right)
""",
    "api.strict_rule_fields_are_validated_before_filtering": """
offscreen = rule("2050-01-01")
variants = [
    {"zone":"Mars/Olympus_Mons"}, {"id":""}, {"id":"   "}, {"start":"9:00"},
    {"start":"09:00:00"}, {"end":"09:00"}, {"end":"24:00"},
    {"weekdays":[True]}, {"weekdays":[1,1]}, {"weekdays":[]}, {"weekdays":[8]},
    {"first":"20500101"}, {"first":"2050-1-01"}, {"first":"2101-01-01"},
    {"last":"2049-12-31"}, {"extra":"unused"},
]
for invalid in variants:
    rejects([rule(), dict(offscreen, **invalid)])
missing = dict(offscreen); del missing["zone"]
rejects([missing]); rejects([None]); rejects({"rules":[]})
""",
    "api.repeated_calls_do_not_edit_input": """
events = [rule(), rule(start="09:25", end="10:30")]
copy = deepcopy(events)
bounds = window("2024-01-01T00:00Z", "2024-01-02T00:00Z")
assert expand(events, *bounds) == expand(events, *bounds)
assert events == copy
""",
    "api.short_query_over_long_running_schedules": """
rules = [rule("2024-01-01", label=f"team {index}", weekdays=list(range(1,8)),
              first="1900-01-01", last="2100-12-31") for index in range(64)]
expect(rules, "2024-01-01T09:45Z", "2024-01-01T10:10Z",
       [(label, "2024-01-01T09:45Z", "2024-01-01T10:00Z") for label in sorted(r["id"] for r in rules)])
""",
    "api.seeded_utc_minute_coverage_property": """
import random

def wall(minutes):
    return f"{minutes // 60:02}:{minutes % 60:02}"

rng = random.Random(676)
base = dt("2024-01-01T00:00Z")
for _ in range(18):
    rules = []
    labels = ("desk", "night", "info")
    low = rng.randrange(1, 4*1440)
    high = low + rng.randrange(30, 2*1440)
    covered = {label:set() for label in labels}
    for _ in range(rng.randint(4, 12)):
        label = rng.choice(labels)
        week = rng.sample(range(1,8), rng.randrange(1,5))
        begin, end = rng.sample(range(1440), 2)
        rules.append(rule(start=wall(begin), end=wall(end), label=label, weekdays=week, last="2024-01-07"))
        for day in range(7):
            if day+1 in week:
                first = day * 1440 + begin
                last = day * 1440 + end + (1440 if end < begin else 0)
                covered[label].update(range(max(low, first), min(high, last)))
    expected = []
    for label, minutes in covered.items():
        for begin in sorted(m for m in minutes if m-1 not in minutes):
            end = begin + 1
            while end in minutes:
                end += 1
            expected.append((label, base + timedelta(minutes=begin), base + timedelta(minutes=end)))
    expected.sort(key=lambda x: (x[1],x[2],x[0]))
    result = expand(rules, base + timedelta(minutes=low), base + timedelta(minutes=high))
    assert result == expected, (rules, expected, result)
""",
}

# Exercise an actual ZoneInfo file-open error without depending on the system
# tzdata or changing process credentials.
UNREADABLE_TZIF = """
import errno
import os
from pathlib import Path
from resource import RLIMIT_NOFILE, getrlimit, setrlimit
import sys

key = sys.argv[1]
path = Path(os.environ["PYTHONTZPATH"]) / key
assert ZoneInfo.no_cache(key).utcoffset(datetime(2024, 1, 1)) == timedelta(0)
limits = None
path.chmod(0)
try:
    try:
        ZoneInfo.no_cache(key)
    except PermissionError:
        pass
    else:
        # Root may bypass file mode bits. Lower only this child's soft limit
        # so the same real open fails with EMFILE even in that environment.
        limits = getrlimit(RLIMIT_NOFILE)
        setrlimit(RLIMIT_NOFILE, (0, limits[1]))
        try:
            ZoneInfo.no_cache(key)
        except OSError as error:
            assert error.errno == errno.EMFILE, error
        else:
            raise AssertionError("the synthetic zone can still be read")
    rejects([rule(zone=key)])
finally:
    if limits is not None:
        setrlimit(RLIMIT_NOFILE, limits)
    path.chmod(0o600)
"""


def unreadable_tzif_is_value_error(candidate):
    key = "Bench/Unreadable"
    with tempfile.TemporaryDirectory(prefix="calendar-zone-") as directory:
        zone = Path(directory) / key
        zone.parent.mkdir()
        # One UTC offset type, no leap seconds or transitions, one abbreviation.
        header = b"TZif\x00" + bytes(15) + struct.pack(">6I", 0, 0, 0, 0, 1, 4)
        data = struct.pack(">ibb", 0, 0, 0) + b"UTC\x00"
        zone.write_bytes(header + data)
        result = run(candidate, ["-c", SETUP + UNREADABLE_TZIF, key],
                     env={**ENV, "PYTHONTZPATH": directory})
    return result is not None and result.returncode == 0


STANDARD = {"id": "desk", "zone": "UTC", "weekdays": [1], "first": "2024-01-01",
            "last": "2024-01-01", "start": "09:00", "end": "10:00"}


def records(label, left, right):
    return [{"id": label, "start": left, "end": right}]


def timestamp(value):
    if not isinstance(value, str) or not value.endswith("Z"):
        raise ValueError("expected an ISO UTC endpoint ending in Z")
    result = datetime.fromisoformat(value[:-1] + "+00:00")
    if result.utcoffset() != timedelta(0):
        raise ValueError("expected an aware UTC endpoint")
    return result


def dashboard_matches(output, expected):
    def normalize(rows):
        if not isinstance(rows, list):
            raise ValueError("expected a JSON array")
        result = []
        for row in rows:
            if not isinstance(row, dict) or row.keys() != {"id", "start", "end"} or not isinstance(row["id"], str):
                raise ValueError("expected the three dashboard fields")
            result.append((row["id"], timestamp(row["start"]), timestamp(row["end"])))
        return result

    try:
        return normalize(json.loads(output)) == normalize(expected)
    except ValueError:
        return False


def cli_cases():
    valid = ("2024-01-01T00:00:00Z", "2024-01-02T00:00:00Z")
    yield ("cli.ordinary_dashboard", [STANDARD], valid,
           records("desk", "2024-01-01T09:00:00Z", "2024-01-01T10:00:00Z"))
    yield ("cli.overnight_partial", [dict(STANDARD, start="23:00", end="02:00")],
           ("2024-01-02T01:15:12.123456Z", "2024-01-02T01:30:00Z"),
           records("desk", "2024-01-02T01:15:12.123456Z", "2024-01-02T01:30:00Z"))
    yield ("cli.invalid_early_and_late_rules_produce_no_partial_stdout",
           [STANDARD, dict(STANDARD, zone="Mars/Sandbox")], valid, None)
    yield ("cli.non_array_and_malformed_json", '{"bad":', valid, None)
    yield ("cli.non_array_valid_json", {"rules":[STANDARD]}, valid, None)
    yield ("cli.rejects_naive_timestamps", [STANDARD],
           ("2024-01-01T00:00:00", "2024-01-02T00:00:00Z"), None)
    yield ("cli.rejects_non_iso_datetime_separator", [STANDARD],
           ("2024-01-01_00:00:00+00:00", "2024-01-02T00:00:00Z"), None)
    yield ("cli.explicit_offset_and_fold", [dict(STANDARD, first="2024-11-03", last="2024-11-03",
          weekdays=[7], zone="America/New_York", start="01:20", end="01:40")],
          ("2024-11-03T01:30:00-04:00", "2024-11-03T01:35:00-05:00"),
          records("desk", "2024-11-03T05:30:00Z", "2024-11-03T06:35:00Z"))


def run(candidate, args, *, env=ENV):
    try:
        return subprocess.run([sys.executable, "-B", *args], cwd=candidate, env=env,
                              capture_output=True, text=True, encoding="utf-8", timeout=12)
    except (OSError, subprocess.TimeoutExpired, UnicodeError):
        return None


def main():
    candidate = Path(sys.argv[1]).resolve(strict=True)
    checks = {}
    for name, body in API.items():
        result = run(candidate, ["-c", SETUP + body])
        checks[name] = {"passed": result is not None and result.returncode == 0}
    checks["api.unreadable_zoneinfo_is_value_error"] = {"passed": unreadable_tzif_is_value_error(candidate)}
    with tempfile.TemporaryDirectory() as directory:
        rules_path = Path(directory) / "rules.json"
        for name, rules, bounds, expected in cli_cases():
            rules_path.write_text(rules if isinstance(rules, str) else json.dumps(rules), encoding="utf-8")
            result = run(candidate, ["-m", "recurring_hours", str(rules_path), *bounds])
            passed = False
            if result and expected is None:
                passed = result.returncode == 2 and result.stdout == "" and bool(result.stderr.strip())
            elif result and result.returncode == 0:
                passed = dashboard_matches(result.stdout, expected)
            checks[name] = {"passed": passed}
    print(json.dumps({"passed": sum(case["passed"] for case in checks.values()),
                      "total": len(checks), "checks": checks}))


if __name__ == "__main__":
    main()
