# AiMem NAS / LAN project-history sharing (future design note)

**Status: concept only.** This note records a future direction. It is not an implementation plan for the current runtime, and it does not change local sync, database formats, or metadata.

## Shape of the system

- A NAS is an always-on shared archive for selected project history.
- One AiMem server owns the local database. Clients do not open the server's database file directly.
- Do not put the live database on SMB or NFS. File locking, WAL behavior, partial copies, and concurrent writers make a network-mounted database an unsafe sharing boundary.
- LAN discovery is optional and opt-in. If enabled, it sends only a minimal announcement that a server is available and how to begin pairing; it does not announce project history or record bodies.
- Authenticate paired clients over an encrypted connection. Being on the LAN does not establish trust. Authentication alone is not project access: each project needs an explicit authorization decision.

## Publish and pull rules

- Publishing is explicit. Before anything leaves the local project, show a preview of the project, selected history, source, limits, and destination, then require confirmation.
- A publish operation must not be implied by local session sync, database copying, checkout binding, or LAN discovery.
- Readers use a read-only pull path. A pulled copy is a local snapshot that a reader may inspect, search, or keep offline; it is not a writable replica of the server.
- Deletion on the server does not recall or erase pulled copies. The UI and documentation must make this limitation visible.
- There is no automatic merge. If histories diverge, keep them separate and require a later, explicit handoff or import decision.

## Defer the sharing body

Do not choose or implement the shared record body yet. First run a practical handoff test that compares:

1. the original Pi session JSONL, and
2. the filtered AiMem export of the same work.

The test should use representative, non-sensitive fixture data only. Ask the same questions of both: what was done, what worked or failed, why a decision was made, and what remains open. Track incorrect conclusions separately from answers that correctly say the evidence is missing. Omitted context may need a more explicit handoff; do not assume raw native logs are safe to share.

## Minimal staged roadmap

1. **Handoff evidence:** define the fixture and run the native-JSONL versus filtered-archive comparison; publish the evidence and gaps.
2. **Server boundary:** prototype a single-owner local archive service with no external listener until trust controls are in place.
3. **Trust controls:** add opt-in pairing/authentication and per-project authorization; test denial by default and authorization changes.
4. **Explicit publish:** add the preview/confirm flow, provenance, limits, and a durable indication of what was published.
5. **Optional discovery:** add the minimal LAN announcement only after direct, authenticated connection works without discovery.

## Failure checks before any wider pilot

- A client cannot read or write the NAS database through SMB/NFS.
- An unpaired client cannot connect, and a paired client cannot read an unauthorized project.
- Discovery is off by default and reveals no project names, history, or bodies.
- Local sync never publishes, and a checkout bind never grants sharing access.
- A publish preview names the exact project and selection; cancel leaves the server unchanged.
- A reader cannot mutate the server through a read-only pull, and a pulled copy remains after the server deletes its source.
- Divergent copies do not auto-merge or silently overwrite one another.
- The handoff test has evidence for format fidelity, provenance, size, filtering, and import behavior; unknowns remain listed as evidence gaps.

Until these checks and the handoff evidence exist, keep project-history sharing out of the runtime and metadata.
