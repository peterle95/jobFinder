# Local Julia-1 sidecar

## Verified protocol (not live inference evidence)

Stock llama.cpp **b11513**, commit `71ad0590f4808b6202f9213d166913858c73b1bc`, supports native typed classification. No chat adapter or generated probability wrapper is needed:

- [Pinned server documentation](https://github.com/ggml-org/llama.cpp/blob/71ad0590f4808b6202f9213d166913858c73b1bc/tools/server/README.md#post-v1systemone-typesafe-compatible-system-one-api): POST `/v1/systemone`, `state`, questions with `type`, `instructions`, `criteria`; choice responses contain `type`, `choice`, `probabilities`, `confidence`, plus returned `model` and `usage`.
- [Pinned route registration](https://github.com/ggml-org/llama.cpp/blob/71ad0590f4808b6202f9213d166913858c73b1bc/tools/server/server.cpp) registers `routes.post_systemone`. [Merged implementation PR](https://github.com/ggml-org/llama.cpp/pull/29818) explicitly includes Julia-1.
- [Upstream Julia GGUF model card](https://huggingface.co/ggml-org/Julia-1-GGUF): decision model, Apache-2.0, explicitly requires this API. A normal chat model returns 501, not typed classification.

jobFinder already sends this native shape and validates every returned choice/probability/confidence. There is no translation layer. Run identity comes from the response, not the Provider picker. Native probabilities are not guaranteed calibrated for Career Materials; EN/DE/IT quality still requires live evaluation.

The [pinned `post_systemone` handler](https://github.com/ggml-org/llama.cpp/blob/71ad0590f4808b6202f9213d166913858c73b1bc/tools/server/server-context.cpp#L5740-L5824) parses state/questions and returns `meta->model_name`; it does not select a model from the request's `model` field in single-model mode. Thus the existing `jev-latest` request field does not stamp Julia Runs or require rewriting the contract.

## Download and start

1. Download the appropriate Windows CPU/GPU archive from [b11513 releases](https://github.com/ggml-org/llama.cpp/releases/tag/b11513); extract the executable and its accompanying DLLs together. Confirm `llama-server --version` reports b11513. Alternatively build that pinned source with CMake, targeting `llama-server`.
2. Download `Julia-1-Q8_0.gguf` from [the upstream file list](https://huggingface.co/ggml-org/Julia-1-GGUF/tree/main). Downloads require network; inference afterwards does not. Keep the actual filename/path; no weights are bundled with jobFinder.
3. From the extracted executable directory, run (replace the model path as needed):

```powershell
.\llama-server.exe -m Julia-1-Q8_0.gguf --alias Julia-1-Q8_0 --host 127.0.0.1 --port 8080 -np 1 -c 8192 -b 8192 -ub 8192 --offline
```

Single-model mode is intentional; do not use router mode with the app's legacy request model selector. Keep the process running. Bind only loopback, do not enable remote RPC, tools or MCP, and avoid prompt logging for sensitive inputs. The app disables proxies/redirects and rejects off-device local endpoints. This does not sandbox a malicious server.

4. Select **Julia-1 (local sidecar, offline)** in Settings. Endpoint: `http://127.0.0.1:8080/v1/systemone`. No key. Save & check setup sends only a fixed connection-check string. PostgreSQL is optional for session Evaluations; OpenCode document generation is separate and may use network.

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
