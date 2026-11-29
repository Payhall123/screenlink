# ScreenLink pricing & business model

## 1. The anchor

Public ScreenConnect pricing (2026):

| Plan | Annual (per tech/mo) | Monthly | Notes |
|---|---|---|---|
| One | $30 | — | 1 session, 10 unattended agents, annual only |
| Standard | $47 | $62 | 3 sessions, unlimited agents, Backstage, CLI, recording |
| Premium | $57 | $72 | 10 sessions, video audit, diagnostics, camera |
| Enterprise | Custom | Custom | PAM, multi-year, premium support |

The buyer is usually a 1–20 person IT team or MSP. At 5 techs, Standard is **$2,820/year**; Premium is **$3,420/year**. That is the number ScreenLink attacks.

## 2. Proposed packaging

| Plan | Price | Target | Included |
|---|---|---|---|
| **Starter** | $0 | Trial, students, solo break/fix | 1 tech, 3 devices, ad-hoc sessions, view-only browser share, chat |
| **Pro** | **$12/tech/mo** (annual) or $15 monthly | Solo techs, small MSPs | Unlimited devices, 3 concurrent, full control, files, CLI, recording, toolbox, audit |
| **Business** | **$29/tech/mo** | Growing MSPs | 10 concurrent, SSO, roles, recording archive, custom branding, priority support |
| **Business Workforce** | **$99/mo** | Companies managing company-owned endpoints | Consent-based monitoring + visible remote support/full control, device lock/restart/disable, per-device feature restrictions, up to 25 employees, CSV export |
| **Self-hosted** | **$0 software** | Regulated / privacy-first | Full Pro feature set on your own server; paid support optional |
| **Support** | $99/mo | Self-hosters | Email/priority support, upgrade help |

Add-ons:
- Business Workforce: **$99/mo** flat (up to 25 employees; volume pricing above that)
- Extra concurrent session: +$5/tech/mo
- Recording storage (100 GB): +$5/mo
- Branded agent + custom domain: +$19/mo
- Onboarding/migration: $199 one-time (optional)

Annual discount: 20% (2 months free). No setup fee. Cancel anytime.

## 3. Why this is defensible

- **Cost structure.** A JPEG-relay session uses ~2–6 Mbps; at 8 fps and ~120 KB/frame it is ~1 MB/s (~3.6 GB/hour). On a $6/TB VPS that is ~$0.02/hour, or ~$2/month for 100 support hours. WebRTC will cut this further.
- **No per-seat sales team.** Self-serve checkout, docs and a free tier replace SDRs and demo calls.
- **Self-hosted funnel.** Free self-hosted creates trust and word-of-mouth; cloud is the convenience upsell.
- **Narrow scope.** We do not fund PAM, RMM, VoIP or a marketplace. That is where the incumbent's cost (and price) comes from.

### Rough unit economics (Pro, annual)

| Item | Monthly |
|---|---|
| Revenue | $12.00 |
| Stripe (2.9% + $0.30) | -$0.65 |
| Server + bandwidth (allocated) | -$1.50 |
| Support (allocated) | -$1.00 |
| **Gross margin** | **~$8.85 (74%)** |

At 1,000 Pro seats: ~$8.8k/month gross profit before engineering. The model works if churn stays under ~3%/month.

## 4. Go-to-market

**Beachhead:** MSPs with 2–15 techs, retail/POS support companies, school IT, independent repair shops. They feel the per-tech price and do not need PAM.

**Channels:**
1. Comparison landing pages (“ScreenConnect alternative”, “TeamViewer alternative”) with honest feature tables.
2. MSP communities (Reddit r/msp, Discord/Slack groups, local IT meetups).
3. Open-source/self-hosted communities (r/selfhosted, Hacker News launch).
4. Integrations with PSA/ticketing tools via webhooks.
5. Design-partner program: 20 MSPs get Pro free for 6 months in exchange for feedback and a case study.

**Sales motion:** self-serve trial → 14-day Pro trial → card. No demo required. Enterprise/self-hosted support is a paid call.

**Trust:** publish a security whitepaper, a status page, a sub-processor list, and a clear consent policy. Remote-access software is a scam-adjacent category; trust is the conversion lever.

## 5. Risks and mitigations

| Risk | Mitigation |
|---|---|
| Scam/misuse reputation | Visible agent, consent prompt, audit log, no stealth mode, abuse reporting |
| SmartScreen warnings | Code-sign the agent; publish checksums |
| “Cheap = insecure” perception | Security page, pen test, SOC 2 roadmap, transparent architecture |
| Incumbent price cut | Stay self-hosted-first and own the privacy segment |
| Support burden | Strong docs, in-app diagnostics, community forum, paid support tier |
| Bandwidth costs | WebRTC + adaptive quality; cap fps/quality per plan |
| Platform gap (macOS/Linux) | Roadmap; start with Windows where most POS/helpdesk fleets are |

## 6. Milestones

1. **0–3 months:** 20 design partners, 100 self-hosted installs, signed Windows agent, recording archive.
2. **3–6 months:** macOS agent, SSO, Stripe billing, public API, 1k GitHub stars.
3. **6–12 months:** Linux agent, WebRTC, roles/tenancy, SOC 2 Type I, 1,000 paying seats.
