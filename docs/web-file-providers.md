# External file providers for hosted FigCraft

FigCraft's web editor can use file storage supplied by the page that hosts it. This is an
optional extension of the existing [host mode](../packaging/web/README.md#host-mode-hostparent-or-the-pages-own-document).
It uses the provider messages in the shared [craft-web-host contract](https://github.com/storytold/craft-libs/pull/5194).
The host manages storage, users and access to each resource.

## Enable the provider

Use the existing same-origin parent mode or set `data-host="page"` on the editor canvas.
Wait for `figcraft:ready` with `provider: true`, then send `figcraft:provider-resources` with a fresh
`connectionId` and the account's `.figcraft` projects. An empty list is valid. FigCraft remains on
its original file flow until it receives this message. The standalone web editor and the
desktop editor have their ordinary file controls.

In parent mode, the parent sends and receives messages with the iframe's exact origin. In
page mode, send and listen for `CustomEvents` on the canvas. Any script running in the hosting
page can act as that host in page mode. Load only scripts you trust, authenticate users and
authorize each read and write on the storage service. Connection IDs and request IDs correlate
work. They grant no access to files.

Send `figcraft:provider-enabled` with `enabled: false` to pause new requests. Accepted requests
can still settle. To switch accounts, send `figcraft:provider-disconnect` for the old connection
and send the new account's resources under a new ID. Disconnect clears the old resource list
and releases pending requests without acknowledging persistence. Open tabs retain their edits.
Use Save As after connecting again to choose storage for a project from the retired account.
A reply from a disconnected account cannot change those tabs or the new resource list.

## Open and save

- Provider projects appear separately from local history on Home and in File → Open Recent.
  When FigCraft sends `figcraft:provider-open`, supply the requested native archive as bytes in
  `figcraft:provider-opened`, or send `figcraft:provider-open-failed`.
- When FigCraft sends `figcraft:provider-choose-destination`, answer `figcraft:provider-destination`
  with provider, device or cancel and the request's IDs. The provider choice triggers
  `figcraft:save` with `connectionId` and the captured native project. A device choice downloads
  a copy in the browser. A cancellation keeps the document open.
- Send `figcraft:provider-saved` with the stored resource ID only after persistence succeeds.
  A bound Save must acknowledge the resource FigCraft requested to overwrite. Save As may
  choose a distinct resource. Send `figcraft:provider-save-failed` on failure. The ordinary
  `figcraft:saved` reply serves the existing managed-save flow.
- A durable reply applies to the captured document and stored checkpoint. Content, history and
  branch changes made after capture stay unsaved. Saving a device copy or cancelling does not
  acknowledge provider storage. Close flows wait for a pending save and recheck the tab before
  closing. A request times out after 30 seconds without its matching reply.

The shared transport limits provider lists to 100 entries and transfers to 80 MiB. FigCraft
accepts native `.figcraft` archives and reports a failed open if the host sends an unreadable
file. The existing ordinary host messages still support their original modes.

## Dependency preview

This branch temporarily pins the shared web host to the exact public head of craft-libs #5194.
Once that change lands, update the dependency to the official revision that contains it.
