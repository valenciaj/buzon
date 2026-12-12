# Assistant (Jev)

Buzón can get help from **Jev**, the decision model by [TypeSafe AI](https://typesafe.ai). Jev doesn't write text: it picks between options and says how sure it is. Buzón uses it for three things:

- **Screener**: next to each new sender you'll see a suggestion, for example *approve, to News (92 %)*. Tap **Apply** to take it, or decide yourself with the usual buttons.
- **Suggested rules**: in **Settings › Senders** you'll see rules based on what you've already decided. For example, if you've blocked three senders from `offers.example`, it suggests blocking that whole domain. **Create rule** saves it; **Dismiss** keeps it from coming back. It never suggests domains everyone uses, like `gmail.com`.
- **Labels**: if you have labels, it suggests one for new mail. You'll see it above the message, with **Add it** and **Dismiss**.

## Turning it on

It's off. If your administrator has set it up, **Settings › Appearance** shows **Assistant (Jev)** with three modes:

| Mode | What it does |
|---|---|
| Off | Nothing is sent to Jev. |
| Suggestions only | It suggests; you decide with one tap. |
| Label for me | It also adds the label on its own when it's very sure. |

You always decide who to approve or block: the assistant never does it on its own.

## What is sent

Only the **sender** (name and address) and the **subject**. Never the content of the email, the recipients or the attachments. For suggested rules, at most the domain names.

## Your rules win

- Anyone matching one of your sender rules never reaches the Screener, so the assistant doesn't even see them.
- If one of your filters labels a message, the assistant doesn't suggest another label.
- If Jev is slow or fails, Buzón works as usual, without suggestions.
