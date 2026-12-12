# bus_graph

Bus Graph plugin for the Kroner Host. Replaces the built-in Bus Graph tab.

Subscribes to the kernel's `bus.snapshot` topic (published once per second
while a plugin listens) and renders the three-column graph - publishers,
topics, subscribers - with link weights from the traffic rates. Column order
minimises crossing links (barycentre sweeps, done by the shared UI kit).
A traffic-per-topic table sits below the graph.

The painting itself lives in `kroner_ui_kit` (`UiNode::BusGraph`), so any
host rendering plugin panels gets the same visualization.

Panel id: `bus_graph_panel`; "Bus Graph" entry in the Window menu.
