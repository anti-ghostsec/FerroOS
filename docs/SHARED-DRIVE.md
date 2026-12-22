# Shared Drive (draft spec)

One drive, the same on every PC you pair, holding the folders each PC
shares, side by side under their own names. Three PCs each sharing a
folder means every one of them shows a Shared Drive like this:

```
Shared Drive
├── Movies        (lives on the desktop PC)
├── Pictures      (lives on the research PC)
└── Downloads     (lives on the laptop)
```

Where a folder really lives isn't in its name. Properties on it (or on
anything inside it) says which PC has it and where on that PC, whether
others may change it, and whether that PC is on right now. Only if two
PCs share folders with the same name does the second get its PC's name
added ("Music", "Music (laptop)"), so neither hides the other; the two are
never merged.

Files stay where they are. Opening a film on the laptop that lives on the
desktop PC reads it over the home network as it plays: nothing is copied
to the laptop's disk, so a full disk doesn't matter.

## What it must and mustn't do

- Only PCs you paired, by hand, can see or reach anything. No accounts, no
  server of ours or anyone's, nothing sent to the internet, ever.
- It works only on networks you marked as home. Anywhere else (a café's
  Wi-Fi) the drive is empty, nothing listens and nothing is broadcast.
- Every byte between PCs is encrypted and both ends prove who they are.
  Keys are agreed with X25519 and ML-KEM-768 together, as Wisp's HTTPS is.
- Read-only unless you tick "Others may change and delete files" on a
  folder. A PC that can read a folder can't see anything outside it, and
  links pointing out of it lead nowhere.
- No logs, no list of who opened what, no thumbnails or cache written to
  disk. What's read ahead for smooth playback is kept in memory only. The
  program prints nothing to a log (its output goes to /dev/null), and sudo
  records nothing when it opens the firewall (`!syslog, !pam_session` for
  that one command). Which PCs are there now is kept in memory
  (`$XDG_RUNTIME_DIR`) for Settings, gone when the drive stops.
- Any number of PCs can be paired; nothing is limited to three. Finding
  them sends as many packets as it takes (32 PCs to a packet), and each
  paired PC gets its own few connections, so one can't use them all.
- What you set stays set: shared folders, paired PCs, home networks and
  on or off are kept in `~/.config/ferro/shared` (mode 0600), and the
  drive starts by itself at each log on, so after a restart everything is
  back as it was. On plain Debian, `ferro-shared autostart on` does the
  same with a systemd user service. If it isn't running (right after an
  update, before the next log on), turning it on, marking home, showing a
  code or typing one starts it: pairing needs it, as only the running drive
  opens the firewall for the home network. One drive runs at a time.
- A PC that's off or away just isn't in the drive; nothing hangs waiting
  for it.

## Parts

`ferro-shared` (Rust, one program, runs as you, not root):

- **Server**: serves the folders you share to paired PCs. Each request's
  path is opened with `openat2(RESOLVE_BENEATH | RESOLVE_NO_MAGICLINKS)`
  from the shared folder, so `..` and links can't leave it. The process is
  shut in with Landlock (only the shared folders, read-only where they are)
  and a seccomp filter, as ferro-jail does for programs.
- **Drive**: a FUSE file system mounted at `$XDG_RUNTIME_DIR/Shared Drive` (in
  memory, never on disk) and shown in My
  Computer next to the disks. Properties on anything in it says which PC
  it's really on and its path there. Reads ask the PC that has the file for the
  part being read, so seeking in a film is instant. Directory listings
  are kept for a few seconds in memory so File Explorer stays quick.
- **Pairing**: Settings → Shared Drive → Pair a PC. One PC shows a code
  of eight digits, you type it on the other. The code is only used once,
  for a few minutes, and a wrong guess ends it (SPAKE2, a password-
  authenticated key exchange, so the code can't be guessed by watching the
  network). Both PCs must be on a network marked as home. Each PC then keeps the other's public key; that is the pairing.
  Unpairing on either side forgets the key.
- **Finding each other**: a small encrypted "who's here" packet goes to
  the home network; only paired PCs can read it or answer. Where a PC was
  is kept in memory only, never on the disk, so there's no record of which
  address each PC had. Reading a shared folder doesn't change the time its
  files were last read on the PC they're on, either. Nothing is
  announced in the clear (no mDNS, no NetBIOS), so a stranger on the
  network can't even tell the drive exists.

Transport: TLS 1.3 (rustls) with the PCs' own keys in place of
certificates (raw public keys, pinned at pairing), key exchange
`X25519MLKEM768`. One TCP port, opened by the firewall only on home
networks and only to the home network's own addresses.

## Settings

Settings → Shared Drive:

- Folders this PC shares, each with "Others may change", and Stop
  sharing. "Add a folder..." chooses one to share, starting in the home
  folder. A folder can also be shared from its right-click menu in File
  Explorer (Share on Shared Drive), or with the "Shared" tick in its
  Properties.
- Paired PCs (name, on or away, Unpair)
- Home networks (this one: Mark as home / Forget)
- Turn the Shared Drive off (closes the port, unmounts the drive)

## Works with the rest of FerroOS

- **The VPN stays on.** The VPN kill switch blocks the home network today
  (everything but the tunnel is dropped). WireGuard's routes already send
  home-network addresses straight to the router, so only the kill switch
  is in the way. Shared Drive adds one narrow rule to it: to and from the
  paired PCs' addresses, on Shared Drive's port, on a home network, and
  nothing else. Everything going to the internet still goes through the
  VPN or nowhere, and if the VPN drops the internet is still blocked. The
  rule is taken out when you leave the home network, unpair the last PC
  or turn Shared Drive off. Someone else on the network faking a paired
  PC's address gets nothing: the connection still has to prove the
  paired key.
- **Away from home** (the laptop elsewhere), going through the VPN to the
  other PCs works only if the VPN lets its own devices reach each other,
  which a VPN you run yourself can and paid VPNs usually don't. Shared
  Drive then uses the VPN's addresses in place of the home network's; the
  same pairing and encryption apply.
- **Tor mode** sends everything through Tor and blocks the rest; Shared
  Drive gets the same narrow home-network rule there.
- **A PC on plain Debian** has its own VPN app, not FerroOS's. If its VPN app has a kill
  switch, it needs its own "allow the local network" setting turned on.
- Plain Debian gets the same program and a user service;
  it needs `fuse3`, which Debian has.
- Android: later, as a part of a FerroOS Files app; not in the first
  version.

## Rejected

- **Windows sharing (SMB/Samba)**: large, a long history of remote holes,
  announces itself on the network, passwords instead of keys.
- **NFS**: trusts whatever user ID the other PC claims unless Kerberos is
  set up.
- **sshfs**: needs an SSH server running as root on every PC and is slow
  for big files (one stream). A fair fallback, not the design.
- **Syncthing**: copies every file to every PC. Media three times over
  fills disks.

## Tests (VM, offline, `cargo xtask shared-test`)

Three VMs on a private virtual network, no internet:

- pairing with the right code works; a wrong one ends it
- each VM's drive shows all three folders under their own names, and
  Properties says which VM each lives on
- two folders with the same name both show, neither hidden
- with the VPN kill switch on: the drive works between the VMs, and
  nothing else gets out except through the tunnel
- read-only folders refuse writes; a ticked one takes them
- `..`, absolute links and links out of a folder are refused
- an unpaired VM gets nothing: without the paired secret its connection
  is closed before TLS starts, and its "who's here" packets get no answer
- a VM turned off leaves the drive within 5 s, nothing hangs
- a 2 GB file read at a random point arrives within 1 s
- nothing new on any VM's disk outside the shared folders after a run
