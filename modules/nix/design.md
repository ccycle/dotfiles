# nix Design

## Garbage collection

- **Every host collects garbage daily and keeps three days of generations.**
  comin deploys each merge to `main`, often dozens a day, and every deploy pins a new system generation.
  Without collection the store grew until mac-mini-m4's 245 GB internal disk tripped `HostVolumeAlmostFull`; the hours with a deploy lost about 0.8 GB each.
- **Three days, not a week:** rollback needs only the last few generations, and comin can redeploy any older commit from the flake.
  A week of generations on the smallest host would hold tens of GB that its disk cannot spare.

## Rejected Alternatives

- **`min-free` / `max-free` (collect only when the disk is nearly full).** It frees store paths during builds without deleting old generations, which are GC roots, so it cannot reclaim what the deploys pinned.
