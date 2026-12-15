### Security

- New Docker environments use a filtered socket. Luna asks before forwarding a held request and refuses startup when TCP port 2375 is reachable. Existing environments keep their original socket. Work-tree binds in new environments await a separate work volume.
- Forget on the original engine now removes resources with verified receipts, including the data volume, before clearing a missing-receipt entry. Settings names volumes still in use and the containers holding them.
- Recovery preserves an unverified replacement if its original disappears. Luna can retire a proxy with changed settings and reports any network still in use.
