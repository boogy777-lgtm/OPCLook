"""Replayed MCP transactions. Billed tokens/turns require a real provider and are not inferred."""
import json
import math
import statistics
import subprocess as sp
import time

import psutil
import tiktoken

PAGES = 20


def sample_processes(procs):
    processes = {p.pid: psutil.Process(p.pid) for p in procs}
    for p in list(processes.values()):
        processes.update((kid.pid, kid) for kid in p.children(recursive=True))
    cpu, rss = 0, 0
    for p in processes.values():
        usage = p.cpu_times()
        cpu += usage.user + usage.system
        rss += p.memory_info().rss
    return cpu, rss


def scenario(count, mode, opts, session, compact):
    apps = mode == "apps"
    records, arguments, delays = [], [], []
    with session(opts, count) as (c, procs):
        instructions = c.init(apps)
        base_cpu, peak_rss = sample_processes(procs)
        start = time.perf_counter()

        def run(name, args):
            before = time.perf_counter()
            result = c.call(name, args)
            elapsed = (time.perf_counter() - before) * 1000
            if name in ("inspect", "ui_snapshot"):
                delays.append(elapsed)
            if not name.startswith("ui_"):
                records.append({"name": name, "result": result})
                if mode == "plain":
                    arguments.append(compact({"name": "opclook_" + name, "arguments": args}))
                else:
                    arguments.append(compact({"name": "execute", "arguments": {
                        "code": "return await tools.opclook." + name + "(" + compact(args) + ")"}}))
            return result

        size_html = 0
        if apps:
            panel = {"panel_id": run("open_monitor", {})["_meta"]["panel_id"]}
            before_html = c.size
            c.document()
            size_html = c.size - before_html
            rows = run("ui_sessions", panel)["structuredContent"]["data"]["sessions"]
            target = dict(panel, session=1, epoch=rows[0]["epoch"], limit=100)
        else:
            run("sessions", {})
            target = {"session": 1, "limit": 100}
        run("ui_browse" if apps else "browse", target)
        for i in range(PAGES):
            args = dict(target)
            if i % 2:
                args.update({"quality": "issues"} if apps else {"issues": True})
            r = run("ui_snapshot" if apps else "inspect", args)["structuredContent"]["data"]
            assert r["total"] == count and len(r["rows"]) == min(
                100, count - r["good"] if i % 2 else count)
            cpu, rss = sample_processes(procs)
            peak_rss = max(peak_rss, rss)
        wall = (time.perf_counter() - start) * 1000
        row = dict(signals=count, mode=mode, calls_model_tools=len(records),
                   calls_ui_tools=PAGES + 2 if apps else 0, resources_read=int(apps),
                   stdio_bytes=c.size, resource_bytes=size_html,
                   p50_ms=round(statistics.median(delays), 2),
                   p95_ms=round(sorted(delays)[math.ceil(.95 * len(delays)) - 1], 2),
                   cpu_ms=round(1000 * (cpu - base_cpu)), wall_ms=round(wall, 1),
                   sampled_rss_mib=round(peak_rss / 2**20, 2))
    return row, records, arguments, instructions


def measure(opts, session, sizes, base, compact):
    assert opts.opencode, "Pass --opencode PATH to the audited checkout"
    enc = tiktoken.get_encoding("o200k_base")
    lengths = lambda texts: sum(len(enc.encode_ordinary(text)) for text in texts)
    results = []
    for count in sizes:
        for mode in ("plain", "code", "apps"):
            row, records, calls, instructions = scenario(count, mode, opts, session, compact)
            # Same calls, with a second Code Mode projection for a script
            # that returns only quality counters instead of every sample.
            count_all = len(records)
            if mode == "code":
                for record in list(records):
                    d = record["result"]["structuredContent"]["data"]
                    reduced = ([d[k] for k in ("total", "bad", "uncertain", "waiting")]
                               if record["name"] == "inspect" else
                               len(d["sessions"]) if record["name"] == "sessions" else d["total"])
                    records.append(dict(record, returned=reduced))
            wire = sp.run(["node", "--disable-warning=ExperimentalWarning", str(base / "scripts/check-opencode-apps.mjs"),
                           str(opts.opencode), "--jsonl"], check=True, text=True, capture_output=True,
                          input="".join(compact(record) + "\n" for record in records))
            payloads = [json.loads(line)[mode] for line in wire.stdout.splitlines()]
            assert len(payloads) == len(records)
            if mode == "code":
                compact_results = payloads[count_all:]
                row.update(counters_only_context_bytes=sum(len(t.encode()) for t in compact_results),
                           counters_only_tokens_proxy=lengths(compact_results))
                payloads = payloads[:count_all]
            assert len(payloads) == len(calls)
            if mode == "apps":
                assert payloads == ['{"ok":true}']
            if mode == "plain":
                assert set(payloads) == {"ok"}
            if mode == "code":
                assert "18446744073709551615" in payloads[2]
            row.update(context_bytes=sum(len(t.encode()) for t in payloads),
                       result_tokens_proxy=lengths(payloads), call_tokens_proxy=lengths(calls),
                       instructions_tokens_proxy=lengths([instructions]),
                       opencode_result_estimate=sum(math.floor(len(t.encode("utf-16-le")) / 7 + .5)
                                                    for t in payloads))
            results.append(row)
            print(row)
    opts.out.mkdir(exist_ok=True, parents=True)
    (opts.out / "live-monitor-benchmark.json").write_text(json.dumps({
        "mode": "test-inbox" if opts.inbox else "native-ipc",
        "scope": "20 cache pages alternating first 100 and issues, after sessions and root browse",
        "provider_usage": None, "provider_calls": None, "tokenizer_proxy": "o200k_base",
        "results": results}, indent=2) + "\n", encoding="utf-8")
