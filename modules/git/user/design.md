# Git User Signing Design

## Purpose

Sign commits with a dedicated agent SSH key read from a file, so signing never waits for a vault unlock.
The key and its threat model belong to [the agent credentials](../../agents/credentials/design.md).

## Trusted Signers

The allowed signers file keeps the personal key beside the agent key, so earlier history still verifies and the user can sign by hand with `-c user.signingKey=`.
comin trusts the same pair (see [the comin module](../../comin/darwin.nix)).
