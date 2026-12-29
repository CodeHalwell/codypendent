"""Protocol fixtures for the notebook runner, without a Jupyter installation."""
import runpy
import unittest
from pathlib import Path

runner = runpy.run_path(str(Path(__file__).resolve().parents[1] / "src-tauri/src/notebook/execute.py"))


def event(msg_type, **content):
    return {"msg_type": msg_type, "parent_header": {"msg_id": "fixture"}, "content": content}


class FixtureKernel:
    def __init__(self):
        self.count = 0
        self.pending = []
        self.reply = {}

    def execute(self, source, allow_stdin, stop_on_error):
        assert not allow_stdin and stop_on_error
        self.count += 1
        other = event("stream", name="stdout", text="unrelated")
        other["parent_header"]["msg_id"] = "other"
        self.pending = [other, event("execute_input", execution_count=self.count)]
        self.reply = event("execute_reply", execution_count=self.count, status="ok")
        if source == "crash":
            self.reply = event("execute_reply", execution_count=self.count, status="error",
                               ename="ValueError", evalue="invalid", traceback=["\x1b[31minvalid\x1b[0m"])
        elif source == "large":
            self.pending.append(event("stream", name="stdout", text="x" * 300000))
        else:
            self.pending.append(event("stream", name="stdout", text="intermediate"))
            self.pending.append(event("clear_output"))
            self.pending.append(event("display_data", data={"text/plain": "result", "text/html": "unsafe"}))
        self.pending.append(event("status", execution_state="idle"))
        return "fixture"

    def get_iopub_msg(self, timeout):
        return self.pending.pop(0)

    def get_shell_msg(self, timeout):
        return self.reply


class RunnerTests(unittest.TestCase):
    def test_preserves_cell_identity_and_stops_on_shell_error(self):
        cells = [{"index": 1, "source": "good"}, {"index": 3, "source": "crash"}, {"index": 4, "source": "skip"}]
        result = runner["execute"](FixtureKernel(), cells)
        self.assertTrue(result["failed"])
        self.assertEqual([cell["index"] for cell in result["cells"]], [1, 3])
        self.assertEqual(result["cells"][0]["outputs"], [
            {"output_type": "display_data", "data": {"text/plain": "result"}, "metadata": {}}])
        self.assertEqual(result["cells"][1]["outputs"][0]["traceback"], ["invalid"])

    def test_rejects_large_outputs(self):
        with self.assertRaises(runner["RunnerError"]):
            runner["execute"](FixtureKernel(), [{"index": 0, "source": "large"}])


if __name__ == "__main__":
    unittest.main()
