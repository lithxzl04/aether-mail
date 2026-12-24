# Provider study • 2026-12-22

High confidence published behavior from [ledger](references.md), untested for Aether. Recheck registrations, consent, quotas and tenant policy before release. See [matrix](../testing/provider-matrix.md).

- V1 S15–17,100–104,119,136. gmail.modify excludes immediate permanent deletion and is restricted. Budget for verification and check assessment requirements before transmitting restricted data through servers. Use separate calendar consent. External testing refresh tokens with mail scopes can expire after seven days. Revocation and six months of inactivity also matter. Desktop loopback supported. Meter Gmail quota units per project and per user/project. Back off Calendar requests with jitter. Gmail history 404 and Calendar sync 410 require scoped rebuilds. Preserve drafts despite Calendar guidance to clear cached state.
- V2 S18–19,105–109,120,137. Prefer delegated Mail.ReadWrite, Mail.Send separately and Calendars.ReadWrite only on demand. Test personal and managed tenant consent. Use code + PKCE and offline_access. Refresh lifetime depends on client and identity, handle revocation. Honor 429 Retry-After. Request immutable IDs consistently for moves within mailbox. Mail delta per folder, calendarView delta scoped by time range. Validate secondary calendars independently.
- V3 S20 documents JMAP session, SMTP/IMAP and CalDAV. Use JMAP tokens for personal tests, OAuth for distribution. Public redirect URIs need registration. Verify open public client metadata requirements for loopback before promising automatic enrollment. Test rateLimit and revocation. No assumption of JMAP calendar parity. S112/S126 guessed subpages returned 404, use integrated S20 guide.
- V4 S21,110–111 document iCloud IMAP/SMTP and app-specific passwords with two-factor authentication. Primary password reset revokes those passwords. Stop retries and surface reauthorization. Verify third-party calendar discovery and app authorization separately. No reliable numeric Apple or Fastmail quota or fixed token lifetime established.

## V5 • First account and OAuth • 2026-12-24

A research agent read the providers' pages. Those marked ✓ were read a second time for the exact sentence. No account was used and no provider was contacted.

|Provider|Without OAuth today|OAuth|What it would test|
|---|---|---|---|
|Fastmail|[API token for JMAP, app password for the rest ✓](https://www.fastmail.com/dev/), for personal use and tests|native programs need no registration ✓|JMAP and IMAP, `MOVE`, QRESYNC|
|iCloud|[app password](https://support.apple.com/en-us/102654), needs two-factor login|none exists|QRESYNC that is not confirmed, no `MOVE`|
|Gmail|app password, needs two-step login|restricted scope, see below|labels, CONDSTORE only|
|Outlook.com, Microsoft 365|no, or not reliably|free registration, but work accounts can block an unverified publisher|nothing before OAuth is built|

- **Google and local programs.** Its [rules ✓](https://developers.google.com/identity/protocols/oauth2/production-readiness/restricted-scope-verification) ask for a yearly security assessment (CASA) if data is stored on or sent through servers, which Aether does not do. But [Mimestream ✓](https://mimestream.com/blog/casa-verified), which is local too, wrote in 2024 that Google extended it to them, and that they pay for it every year. Two [questions](https://discuss.google.dev/t/restricted-gmail-scope-in-a-client-only-app-is-a-security-assessment-required/404126) from October 2026 have no answer from Google. So plan for the assessment. No price was found.
- **Google without verification ✓:** [Personal mode](https://support.google.com/cloud/answer/13464323) works only for the account that made the project. Otherwise there is a limit of 100 users for the whole life of a project. Refresh tokens end after [7 days](https://developers.google.com/identity/protocols/oauth2) while the project is in "Testing". Whether Personal mode avoids that is not stated.
- **Fastmail's [trial ✓](https://www.fastmail.com/help/account/trialaccounts.html):** up to 30 days, no card, 120 messages a day. IMAP only after a check by SMS. Whether API tokens work in a trial is not stated. Afterwards about 5 to 6 dollars a month.
- **iCloud's `MOVE`:** not listed, but a [report ✓](https://codeberg.org/astoff/minimail/issues/6) of July 2026 says that it works anyway, and that client now simply tries it. Aether [refuses such servers](../design/moving-mail.md), so archiving and deleting would not work there.
- **Another project's client ID:** Thunderbird's source asks others not to copy its values. Do not do it.

**Recommendation, for the user to decide:**
1. First account: Fastmail, a new one without real mail. It is the only one that tests both adapters, and later OAuth without a registration.
2. Second: iCloud or a new Gmail account, for servers without QRESYNC.
3. OAuth registration: the maintainer for Microsoft, nobody for Fastmail. For Google, each user brings an own client ID until the assessment is worth its cost. The strongest argument against it: if the maintainer's registration is blocked, all Microsoft users lose access at once.

Medium confidence. Not confirmed: app passwords at Outlook.com, limits on connections, and how Evolution, KMail, Geary and Mailspring register.

## V6 • Who files the sent copy • 2026-12-24

Read by a research agent through a summarizing tool. Nothing was tried with an account.

|Service, mail sent over SMTP|Files a copy in Sent by itself|Basis|
|---|---|---|
|Gmail, Workspace|yes|[Google](https://support.google.com/mail/answer/78892)|
|Microsoft 365|yes, can be switched off per mailbox|[Microsoft](https://learn.microsoft.com/en-us/powershell/module/exchangepowershell/set-mailbox)|
|Outlook.com|yes|only reported|
|iCloud|no|only reported|
|Fastmail|a setting of the account|[Fastmail, 2009](https://www.fastmail.com/blog/using-the-bcc-and-smtp-copy-features/). Today's default unknown|
|Dovecot with Postfix|no|[Dovecot](https://doc.dovecot.org/main/core/config/submission.html)|

- **If both do it,** Gmail reportedly shows two copies.
- **Outlook's servers replace the Message-ID** ([git's manual](https://git-scm.com/docs/git-send-email)). So a search for our own ID cannot tell there whether a copy exists. Whether Gmail keeps it is unknown.
- **Thunderbird** files a copy by default and leaves it to the user to switch that off for Gmail ([source](https://raw.githubusercontent.com/mozilla/releases-comm-central/master/mailnews/mailnews.js), [open request](https://bugzilla.mozilla.org/show_bug.cgi?id=1427619)).
- **Drafts on the server:** IMAP cannot change a message, so every version is a new one and the old one is deleted. With Gmail old versions reportedly pile up ([bug](https://bugzilla.mozilla.org/show_bug.cgi?id=1974867)). Over JMAP a changed draft is a new Email too ([RFC 8621](https://www.rfc-editor.org/rfc/rfc8621.html#section-4)).
- **Time to take back:** Gmail 5 s by default and at most 30 ([Google](https://support.google.com/mail/answer/2819488)), Apple Mail 10 s ([Apple](https://support.apple.com/guide/mail/change-composing-settings-cpmlprefcomp/mac)).

Medium confidence where a provider is named as the source, low where it says reported.
