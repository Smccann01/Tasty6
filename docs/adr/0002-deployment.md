# ADR-0002: Initial deployment model

- **Status:** ACCEPTED
- **Decision:** Linux x86-64 modular monolith for research, recording, replay, and simulation. Broker-write capability becomes a separately deployed executable in Build 14.
- **Reason:** A monolith minimizes distributed-state failure modes while module boundaries remain explicit.
- **Consequence:** Network services require a later ADR justified by isolation, scale, or ownership.

