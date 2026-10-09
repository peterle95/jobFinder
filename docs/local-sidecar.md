# Local Julia-1 / kev-0.8B sidecar

## Verified protocol (not live inference evidence)

Stock llama.cpp **b11513**, commit `71ad0590f4808b6202f9213d166913858c73b1bc`, supports native typed classification. No chat adapter or generated probability wrapper is needed:

- [Pinned server documentation](https://github.com/ggml-org/llama.cpp/blob/71ad0590f4808b6202f9213d166913858c73b1bc/tools/server/README.md#post-v1systemone-typesafe-compatible-system-one-api): POST `/v1/systemone`, `state`, questions with `type`, `instructions`, `criteria`; choice responses contain `type`, `choice`, `probabilities`, `confidence`, plus returned `model` and `usage`.
- [Pinned route registration](https://github.com/ggml-org/llama.cpp/blob/71ad0590f4808b6202f9213d166913858c73b1bc/tools/server/server.cpp) registers `routes.post_systemone`. [Merged implementation PR](https://github.com/ggml-org/llama.cpp/pull/29818) explicitly includes Julia-1.
- [Upstream Julia GGUF model card](https://huggingface.co/ggml-org/Julia-1-GGUF): decision model, Apache-2.0, explicitly requires this API. A normal chat model returns 501, not typed classification.

jobFinder already sends this native shape and validates every returned choice/probability/confidence. There is no translation layer. Run identity comes from the response, not the Provider picker. Native probabilities are not guaranteed calibrated for Career Materials; EN/DE/IT quality still requires live evaluation. The [conservative policy](../README.md#conservative-gates-not-measured-calibration) keeps established 0.70/0.50 gates but requires both confidence and selected probability and withholds scoring evidence for ties. It covers saved-source verification and composition too; raw diagnostics remain unchanged. This is not measured Julia/Kev tuning or a guarantee against confidently wrong unsupported claims.

The [pinned `post_systemone` handler](https://github.com/ggml-org/llama.cpp/blob/71ad0590f4808b6202f9213d166913858c73b1bc/tools/server/server-context.cpp#L5740-L5824) parses state/questions and returns `meta->model_name`; it does not select a model from the request's `model` field in single-model mode. Thus the existing `jev-latest` request field does not stamp Julia Runs or require rewriting the contract.

## Download and start

1. Download the appropriate Windows CPU/GPU archive from [b11513 releases](https://github.com/ggml-org/llama.cpp/releases/tag/b11513); extract the executable and its accompanying DLLs together. Confirm `llama-server --version` reports b11513. Alternatively build that pinned source with CMake, targeting `llama-server`.
2. Download `Julia-1-Q8_0.gguf` from [the upstream file list](https://huggingface.co/ggml-org/Julia-1-GGUF/tree/main). Downloads require network; inference afterwards does not. Keep the actual filename/path; no weights are bundled with jobFinder.
3. From the extracted executable directory, run (replace the model path as needed):

```powershell
.\llama-server.exe -m Julia-1-Q8_0.gguf --alias Julia-1-Q8_0 --host 127.0.0.1 --port 8080 -np 1 -c 8192 -b 8192 -ub 8192 --offline
```

Single-model mode is intentional; do not use router mode with the app's legacy request model selector. Keep the process running. Bind only loopback, do not enable remote RPC, tools or MCP, and avoid prompt logging for sensitive inputs. The app disables proxies/redirects and rejects off-device local endpoints. This does not sandbox a malicious server.

4. Select **Julia-1 / kev-0.8B (local sidecar, offline)** in Settings. Endpoint: `http://127.0.0.1:8080/v1/systemone`. No key. Save & check setup sends only a fixed connection-check string. Review the Saved source boundary for local read authorization; it does not authorize server tools or promise upstream retention for other Providers. PostgreSQL is optional for session Evaluations; OpenCode document generation is separate and may use network. Switching from a hosted Provider is manual: save/check local, then Retry with the frozen posting/snapshots. Old reports and Provider identities remain intact; no automatic hosted fallback or source-file refresh occurs on Retry.

## Select kev-0.8B instead

The [upstream GGUF card](https://huggingface.co/ggml-org/Kev-0.8B-GGUF/blob/e551e319d483ff57e1ff208924b349d397cffc1c/README.md) explicitly requires `/v1/systemone`, links the same native implementation PR, and declares Apache-2.0. Its [actual file list](https://huggingface.co/ggml-org/Kev-0.8B-GGUF/tree/e551e319d483ff57e1ff208924b349d397cffc1c) contains **Kev-0.8B-Q8_0.gguf** (capital K). Download that file, not the original PEFT adapter alone. In Settings choose **kev-0.8B** under **Local engine setup** for its command:

```powershell
.\llama-server.exe -m Kev-0.8B-Q8_0.gguf --alias Kev-0.8B-Q8_0 --host 127.0.0.1 --port 8080 -np 1 -c 8192 -b 8192 -ub 8192 --offline
```

Stop the Julia server first. The setup selector is an instruction aid, not saved engine state or a remote model switch. The saved local Provider/endpoint stays unchanged; the loaded single-model server chooses the engine and returns the Run identity. Restart it with the desired weights, recheck readiness, then start an Evaluation. An alias distinguishes Runs but is server-supplied, not cryptographic proof of loaded weights.

**Trade-off against Julia-1:** Kev Q8 is roughly 812 MB versus Julia Q8 roughly 168 MB, so it costs more disk/memory and may be slower on the same CPU. Both support the native typed contract; no measured jobFinder head-to-head accuracy or latency is available. The [author's Kev card](https://huggingface.co/jaredpalmer/kev-0.8b/blob/main/README.md) reports English only, 8,192-token validated context, weak date arithmetic and out-of-domain performance. Its source-model benchmark/calibration numbers are not evidence for this quantized GGUF on Career Materials. Do not infer DE/IT parity, better accuracy than Julia, or suitability for automated employment decisions; review reports and validate labelled EN/DE/IT samples before relying on thresholds.

For the live check below, use `JOBFINDER_LOCAL_TEST_MODEL = 'Kev-0.8B-Q8_0'` with this real server. Offline HTTP fixtures exercise readiness and completed Evaluations for both distinct returned identities, and UI fixtures render both Runs; they do **not** load weights, prove inference quality or demonstrate durable desktop history. Ticket #53 has no live-weight verification evidence from these fixtures.

## Runnable contract and live Evaluation check

From the repository root, with the real sidecar running and fake-engine mode unset:

```powershell
$env:JOBFINDER_LOCAL_TEST_ENDPOINT = 'http://127.0.0.1:8080/v1/systemone'
$env:JOBFINDER_LOCAL_TEST_MODEL = 'Julia-1-Q8_0'
Remove-Item Env:JOBFINDER_FAKE_JEV -ErrorAction SilentlyContinue
cargo test --manifest-path src-tauri/Cargo.toml real_local_sidecar_accepts_evaluation -- --ignored --nocapture
```

The test exercises the app's actual native HTTP serialization, response validation, readiness and multi-stage Evaluation using synthetic Rust career text. It asserts completion and identity against the configured server alias. Failure is not a passing offline Run. If your returned alias differs, set the expected model accordingly; never substitute a fixture for live evidence.

For offline fixture-only checks: `cargo test --manifest-path src-tauri/Cargo.toml local_`. These test transport/privacy/provenance behavior, **not** Julia inference or calibration. To verify the user flow, disconnect network after downloads, start an Evaluation in the desktop app, inspect the accepted report and Technical details for the returned model, local Provider and privacy line. A live contract check alone does not prove persisted desktop history.

Troubleshooting: 404 means a missing API/older server or wrong URL; 501 means an unsupported model; connection refused means no listening server. Context/token errors need shorter inputs or a model-supported larger context/batch, not fabricated answers. The app's local request timeout is 30 seconds; slow CPU inference can fail readiness or Evaluation. No hosted fallback happens automatically.
