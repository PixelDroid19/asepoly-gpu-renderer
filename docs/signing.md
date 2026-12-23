# Code signing policy

## Status

The initial Windows executable is unsigned. SignPath Foundation has not
approved this project. No signature or sponsorship is claimed. If the project
is accepted, the following attribution will apply to releases signed through
the program.

> Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/)

## Responsibilities

[PixelDroid19](https://github.com/PixelDroid19) maintains the repository,
reviews contributions and is the release approver. Contributors with write
or signing access must use multi-factor authentication. The maintainer reviews
external changes, including changes to build scripts, before merging.
Each signing request requires manual approval in SignPath.

## Scope and verification

Only the Windows renderer built from this repository is eligible for the
proposed signing workflow. Client applications and distribution bundles are
outside its scope. The renderer can be distributed independently or included
unchanged in a host application, including the proprietary AsePoly extension.
We will confirm the intended redistribution with the Foundation before using
its signing service.

The [workflow](../.github/workflows/renderer.yml) tests the renderer on
GitHub-hosted runners. Signing is disabled by default. For a version tag,
the Windows executable must carry the product name AsePoly GPU Renderer and
the matching four-part version. Review the tag, commit, build logs and
[artifact restrictions](signpath.xml) before approving. Only release the
verified signed output for Windows once signing is enabled.

Compare the binary hash to SHA256SUMS. For a signed release, check the
publisher, timestamp and validity in PowerShell.

```powershell
Get-FileHash .\model3d-gpu.exe -Algorithm SHA256
Get-AuthenticodeSignature .\model3d-gpu.exe |
    Format-List Status, SignerCertificate, TimeStamperCertificate
```

## Privacy policy

The renderer exchanges scene data, adapter information and pixel buffers
over loopback only. It does not send information to remote systems.
See [Operation and privacy](../README.md#operation-and-privacy).
