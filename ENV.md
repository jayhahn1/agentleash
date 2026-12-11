# AgentLeash — 환경 버전 (2026-12-12 확인)

- rustc: 1.100.1
- cargo: 1.100.1
- 설치된 타깃: wasm32-unknown-unknown, wasm32v1-none, x86_64-unknown-linux-gnu
- 테스트넷 프로토콜 버전: 30 (soroban-testnet RPC 30.0.1, stellar-core 30.0.0)
- soroban-sdk 최신: 30.0.0 → 핀: `soroban-sdk = "=30.0.0"`
- stellar-cli: cargo install 진행 중 (버전 확인 후 기록)
- 빌드 타깃: wasm32v1-none
- Stellar 번너 지갑 (테스트넷): 공개키 GCFU7G2YY7JH5JU2ZOYF7A3LO4V23GU5GEO4QKIXMTS3ZQ6FOWQPH3Z2, Friendbot 자금 완료. 시크릿은 ~/workspace/crypto/stellar-burner/wallet.txt (mode 600)에만 있음.

주의: 클로드 설계안의 프로토콜 23 / SDK 23.x 가정은 틀림. 실제는 프로토콜 30 / SDK 30.0.0.

## Testnet deployment (2026-12-12 ~05:30 KST) — current
- Contract ID: CDSCDJYZQ3RKKLZS274VCGHK4ATFQ2MQYTVOQCC7PFHIZ2LTZUEAHUS2
- Wasm ID: 43995690d1eb071c8d0b44474375595dfe5c9d2271a25c24bde29d9e40429532
- Network: testnet (protocol 30), RPC https://soroban-testnet.stellar.org
- Deployer: GCFU7G2YY7JH5JU2ZOYF7A3LO4V23GU5GEO4QKIXMTS3ZQ6FOWQPH3Z2 (burner)
- version() = 2, init() done. Clean demo run: deposit 1000 → vault 1000, pay 50 → 950, request id 1, approve → 750, remaining 100.
- Deploy method: Python stellar-sdk 17.0.2 (deploy.py). The stellar CLI cannot reach
  the RPC in this VM (its Rust HTTP client does not go through the egress proxy);
  use the Python SDK for deploy/invoke.
- Stellar CLI: prebuilt binary v30.0.1 in ~/.cargo/bin/stellar (cargo install OOMs).

## Earlier deployment (superseded, 2026-12-12 ~05:20 KST)
- Contract ID: CDUNFHRUJ5NUTI7E5G2OXXN7GT2HXWYHJLIYQCMLGF7SLH55QW2PCTMM (old; demo runs
  accumulated state, so a fresh contract was deployed for a clean demo). Same wasm.
