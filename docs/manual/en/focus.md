# Focus mode

Focus mode puts you back in control of your inbox. It's inspired by Hey: email doesn't just walk in; first you decide who gets to write to you.

## Screener: who can email you

The first time someone emails you, their message doesn't go to your inbox: it waits in the **Screener**. For each sender you decide:

- **Yes**, and where their email goes: **Main**, **News** or **Receipts**.
- **No**: you won't see their email in your boxes again. It's kept in **Screened out** in case you change your mind.

Your contacts, and people you write to, are approved automatically. Mail you already had before connecting the account doesn't go through the Screener either.

![Senders in the Screener](/img/en/por-aprobar.png)

### Sender rules and list

In **Settings › Senders** you can:

- **Create rules** that approve or screen out, in advance, anyone who writes to you for the first time. Each rule matches the sender's address in one of these ways:
  - **Address:** one exact address, like `ana@example.com`.
  - **Domain:** a whole domain and its subdomains, like `example.com` (it also covers `mail.example.com`).
  - **Wildcard:** the whole address with `*` (anything) and `?` (one character), like `*@*.shop.com` or `newsletter*@*`.
  - **Regex:** a case-insensitive regular expression, like `^(info|sales)@.+\.com$`. Use `^` and `$` to anchor it.

  When approving, pick where their email goes or leave it on **Automatic** so Buzón works it out from each message. A new rule also decides on anyone already waiting in the **Screener**. If several match, the most specific wins (address, domain, wildcard and regex, in that order) and, on a tie, screening out wins. Rules win even over your contacts, but they don't change what you already decided about someone.
- **See approved and screened-out senders**, search them, change where their email goes, screen out someone you approved or approve someone you screened out.
- **Forget** a sender: their next email goes through the Screener (and the rules) again.

::: tip Safe expressions
Regexes are checked when you save them and run in linear time: backreferences (`\1`) and lookaround (`(?=…)`) aren't supported, and overly complex ones, or ones that match any address (like `.*`), are rejected.
:::

## Main, News and Receipts

- **Main:** people and what really matters.
- **News:** newsletters, promotions and notifications. Skim them when it suits you.
- **Receipts:** invoices, orders, shipping and tickets.

You can change where a sender's email goes at any time from the header of their conversation.

## The piles

For things you can't deal with right now:

- **Reply Later** (<kbd>l</kbd>): conversations you need to answer. They leave the pile once you reply. **Focus & reply** opens them one after another so you can get through them in one go.
- **Set Aside** (<kbd>p</kbd>): things you want to keep handy (a booking, an order number…).
- **Snoozed** (<kbd>b</kbd>, until tomorrow): they disappear and **bubble up** to the top of Main on the day and time you choose.

## Private notes

On any conversation you can write a **note** only you can see: "call on Tuesday", "quote approved"…

## Tracking pixels

Buzón removes the invisible images some senders use to know whether you open their email, and tells you who they came from.
