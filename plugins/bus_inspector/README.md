# bus_inspector

Message Bus panel plugin for the Kroner Host. Replaces the built-in Message
Bus tab.

- Subscribes to the bus wildcard topic (`"*"`) and logs every message.
- **Publish**: topic + payload input (JSON or text), Enter or the Publish
  button sends the message; `{}` inserts an empty JSON object.
- **Topic picker**: known topics (with subscriber counts, from the kernel's
  `bus.snapshot`) as quick-select; topic chips via the picker.
- **Filter**: free-text filter across sender/topic/payload and a topic
  dropdown; internal service traffic (`log.line`, snapshots, requests) is
  hidden behind a "Service traffic" toggle.
- **Use / Resend**: copy a message's topic+payload back into the Publish
  form, or send the exact message again.

Panel id: `bus_inspector_panel`; "Message Bus" entry in the Window menu.
