Rough notes on how requests are determined.

piece ordering cache:

- every torrent has its own order: priority, partly downloaded pieces first, availability and then index.
- pieces that should not be requested right now are left out of it.

building a list of candidate requests for a peer:

- pieces are scanned in the torrent's pre-sorted order.
- pieces are filtered by whether requests should currently be made for them (hashing, marking, already complete, etc.)
- if requests were added to the consideration list, or the piece was in a partial state, the piece length is added to a cumulative total of unverified bytes.
- if the cumulative total of unverified bytes reaches the configured limit (default 64MiB), piece scanning is halted.

applying request state:

- send the appropriate interest message if our interest doesn't match what the peer is seeing
- sort all candidate requests by:
  - allowed fast if we're being choked,
  - piece priority,
  - whether the request is already outstanding to the peer,
  - whether the request is not pending from any peer
  - if the request is outstanding from a peer:
    - how many outstanding requests the existing peer has
    - most recently requested
  - least available piece
