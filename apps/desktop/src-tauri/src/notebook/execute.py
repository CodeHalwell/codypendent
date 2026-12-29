import json
import os
import queue
import re
import subprocess
import sys
import time


class RunnerError(Exception):
    pass


def kernel_process(path):
    env = dict(os.environ, JPY_PARENT_PID=str(os.getpid()))
    return subprocess.Popen(
        [sys.executable, "-I", "-B", "-m", "ipykernel_launcher", "-f", path],
        env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )


def output_for(kind, data):
    if kind == "stream":
        return {"output_type": kind, "name": data["name"], "text": data["text"]}
    if kind == "error":
        return {"output_type": kind, "ename": data["ename"], "evalue": data["evalue"],
                "traceback": [re.sub(r"\x1b\[[0-9;]*[A-Za-z]", "", line) for line in data["traceback"]]}
    if kind in ("display_data", "execute_result"):
        mime = {k: v for k, v in data["data"].items() if k in ("text/plain", "image/png")}
        result = {"output_type": kind, "data": mime or {"text/plain": "[Unsupported output format]"}, "metadata": {}}
        if kind == "execute_result":
            result["execution_count"] = data["execution_count"]
        return result
    return None


def receive(client, request_id, deadline):
    while time.monotonic() < deadline:
        try:
            event = client.get_iopub_msg(timeout=1)
        except queue.Empty:
            continue
        if event["parent_header"].get("msg_id") != request_id:
            continue
        kind = event["msg_type"]
        content = event["content"]
        if kind == "status" and content["execution_state"] == "idle":
            return
        yield kind, content
    raise RunnerError("The Python kernel timed out. Run fewer cells.")


def confirm_execution(client, request_id, deadline):
    while time.monotonic() < deadline:
        try:
            reply = client.get_shell_msg(timeout=1)
        except queue.Empty:
            continue
        if reply["parent_header"].get("msg_id") == request_id and reply["msg_type"] == "execute_reply":
            return reply["content"]
    raise RunnerError("The Python kernel did not confirm execution.")


def run_cell(client, cell, deadline):
    result = {"index": cell["index"], "execution_count": None, "outputs": []}
    request_id = client.execute(cell["source"], allow_stdin=False, stop_on_error=True)
    remaining = 256 * 1024
    for kind, data in receive(client, request_id, deadline):
        if kind == "execute_input":
            result["execution_count"] = data["execution_count"]
        if kind == "clear_output":
            result["outputs"].clear()
        item = output_for(kind, data)
        if item:
            remaining -= len(json.dumps(item))
            if remaining < 0 or len(result["outputs"]) >= 500:
                raise RunnerError("Cell output exceeded 256 KiB or 500 messages.")
            result["outputs"].append(item)
    reply = confirm_execution(client, request_id, deadline)
    if reply["status"] not in ("ok", "error") or reply.get("execution_count") != result["execution_count"]:
        raise RunnerError("The kernel interrupted execution.")
    if reply["status"] == "error" and not any(item["output_type"] == "error" for item in result["outputs"]):
        result["outputs"].append(output_for("error", reply))
    return result


def execute(client, cells):
    results = []
    deadline = time.monotonic() + 35
    remaining = 384 * 1024
    for cell in cells:
        result = run_cell(client, cell, deadline)
        remaining -= len(json.dumps(result))
        if remaining < 0:
            raise RunnerError("Run output exceeded 384 KiB. Run fewer cells.")
        results.append(result)
        if any(item["output_type"] == "error" for item in result["outputs"]):
            return {"cells": results, "failed": True}
    return {"cells": results, "failed": False}


def run(cells):
    try:
        from jupyter_client import BlockingKernelClient
        from jupyter_client.connect import write_connection_file
        from importlib.util import find_spec
        if not find_spec("ipykernel"):
            raise ImportError
    except ImportError as error:
        raise RunnerError(f"Python needs jupyter_client and ipykernel in {sys.executable}.") from error
    path, _ = write_connection_file(fname=os.path.abspath("kernel.json"), ip="127.0.0.1", key=os.urandom(32).hex().encode())
    client = BlockingKernelClient(connection_file=path)
    client.load_connection_file()
    kernel = kernel_process(path)
    try:
        client.start_channels()
        client.wait_for_ready(timeout=12)
        return execute(client, cells)
    finally:
        if kernel.poll() is None:
            kernel.kill()
        kernel.wait(timeout=2)
        client.stop_channels()


if __name__ == "__main__":
    try:
        print(json.dumps(run(json.load(sys.stdin))))
    except RunnerError as error:
        print(json.dumps({"error": str(error)}))
    except Exception as error:
        print(json.dumps({"error": f"The Python kernel could not finish ({type(error).__name__}). Check jupyter_client and ipykernel."}))
