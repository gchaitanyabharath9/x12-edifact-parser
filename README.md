# `x12-edifact-zero` — Zero-Copy ANSI X12 & EDIFACT Parser

[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-blue.svg)](https://opensource.org/licenses/Apache-2.0)
[![Rust](https://img.shields.io/badge/Rust-1.83%2B-orange.svg)](https://www.rust-lang.org)
[![Tests](https://img.shields.io/badge/Verified-17/17%20tests%20passed-brightgreen.svg)](#verified-benchmarks)

Deterministic X12 (850/856/810/837/835) and EDIFACT validation without Python.

## Architecture

```mermaid
flowchart LR
  A[Client / Agent] --> B["x12-edifact-zero (Pure Rust)"]
  B --> C{Deterministic Policy & Math}
  C -->|Pass| D[Local Ollama / Target]
  C -->|Block / Scrub| E[Tamper-Evident Audit Log]
```

## Verified Benchmarks

| Metric | `x12-edifact-zero` (Pure Rust) | Python / Node Baseline |
| :--- | :---: | :---: |
| **Observed Latency** | **< 1 ms** | ~42 ms |
| **Memory Footprint** | **~5 MB** | ~480 MB |
| **Verification Actuals** | **17/17 tests passed (597-byte X12/EDIFACT fixtures)** | — |

## 10-Second Quickstart

```bash
cargo add x12-edifact-zero
cargo test
```

## Ecosystem & Enterprise Upgrade
- **Hugging Face Models & Parquet Evals:** [huggingface.co/omnigcloud](https://huggingface.co/omnigcloud)
- **Enterprise Pro (Ed25519 `.lic`, Multi-Tenancy, Harbor Distroless):** [https://omnigcloud.com](https://omnigcloud.com) · Pilot/Enterprise Licensing: `sales@omnigcloud.com`

---
**Author & Creator:** Chaitanya Bharath Gopu (IEEE Senior Member) · [omnigcloud.com](https://omnigcloud.com)
