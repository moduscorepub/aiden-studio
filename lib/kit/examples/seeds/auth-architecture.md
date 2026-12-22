# Auth architecture

How `src/auth` signs people in, keeps them signed in, and what every other module is allowed to assume. Owned by the platform team; questions go to #platform-auth.

> [!NOTE]
> This page describes `api` as deployed on v2.14. `POST /login` has no rate limit yet; see the [Incident 0412 postmortem](docs/incident-0412-postmortem.md).

## Modules

| Module | Responsibility | Exports |
| --- | --- | --- |
| `login.controller.ts` | `POST /login` and `POST /logout` | `login`, `logout` |
| `session.ts` | Issues and checks cookie sessions | `issueSession`, `requireSession` |
| `tokens.ts` | Signs, verifies and rotates refresh tokens | `signRefresh`, `verifyRefresh` |
| `password.ts` | bcrypt hashing, 12 rounds | `hashPassword`, `checkPassword` |

Everything outside `src/auth` goes through `requireSession`; nothing imports `session.ts` directly.

## Session model

- Sessions are signed JWTs in an `HttpOnly` `sid` cookie with a 30-day TTL.
- Every session also has a record in Redis under `sess:<id>`, so it can be revoked before it expires.
- Refresh tokens live in Postgres (`refresh_tokens`) and rotate on every use.

## Login flow

```mermaid
flowchart LR
  client(["Client"]) -->|"POST /login"| login["login.controller.ts"]
  login --> pw["password.ts"]
  login --> users[("Postgres · users")]
  login --> session["session.ts"]
  session --> redis[("Redis · sess:*")]
  session -.->|"Set-Cookie: sid"| client
```

## Invariants

1. A request with a valid `sid` resolves to exactly one user.
2. Revoking a session takes effect on the next request; there is no local cache.
3. Passwords never leave `password.ts` in plain text, including in logs.

## Open questions

- [ ] Should a password change revoke every other session?
- [ ] Idle timeout for admin sessions (today they share the 30-day TTL)
- [x] Move refresh tokens out of the JWT payload
