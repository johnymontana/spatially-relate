# Releasing @johnymontana/spatially-relate

The [browser package](../browser/README.md) ships as a public ES module with
TypeScript declarations, the spatial bridge and optional local geometry and raster WebAssembly modules.
The npm version tracks the JavaScript API. The compatibility notes record
the underlying spatial and Relate versions. Publishing does not bump [native
extension versions](native-releases.md) or publish the private Vite app.

## One-time setup

1. In the repository's **Settings → Actions → General**, allow GitHub Actions to
   create pull requests. The preparation workflow uses the built-in GitHub token.
2. Create a GitHub environment named `npm`. Restrict deployments to `main` and
   add a required reviewer if you want a final approval before publication.
3. For an unregistered package, verify you can publish under the
   `@johnymontana` scope. Add a short-lived granular npm token as the **environment secret** `NPM_BOOTSTRAP_TOKEN`.
   Choose **Read and write (publish and stage)** for the scope and enable
   **Bypass two-factor authentication** for unattended publication.
   Revoke this token and delete the secret after the first npm publication.
4. Within two days before the next release, configure an [npm trusted publisher](https://docs.npmjs.com/trusted-publishers/)
   in its settings. Choose GitHub Actions, owner `johnymontana`, repository
   `spatially-relate`, workflow filename `ci.yml`, environment `npm`.
   Allow direct `npm publish`. A new configuration expires if it has no
   successful publish within two days. Later releases use OpenID Connect
   (OIDC) without a stored npm credential.

## Each release

1. Add user-facing changes under **Unreleased** in the
   [browser changelog](../browser/CHANGELOG.md). Use bullets or
   third-level headings. Include migration steps for breaking changes.
2. Run **Actions → Prepare npm release → Run workflow** on `main`. Choose
   `initial` once for 0.4.0, then `patch` for fixes, `minor` for compatible
   additions or `major` for breaking changes. A convention change needs a major
   release and an ADR. Prepare one release at a time.
3. Review the PR's version, date and notes. Approve PR checks if GitHub prompts
   for workflow approval. **Merging the PR requests publication.** A push to
   `main` that introduces a new version heading is the trigger. Ordinary edits under
   Unreleased do not publish.
4. CI builds all three spatial WASM modules and tests the packed TypeScript consumer in
   Chrome. After CI passes,
   including the native extension checks, the publishing job sends that same
   tarball to npm. The final job creates `browser-vX.Y.Z` at the tested
   commit and uses that version's changelog entry and compatibility notes as the GitHub
   release notes. It attaches the same tarball, checksums and size report.

If a job fails, fix any credentials or permissions and **re-run failed jobs** on
the original run. The npm job accepts an existing version only if the registry's
integrity matches the tested tarball. Never replace a published version or move
its tag. If the code needs a correction, prepare a new patch release.

## Dry run

Run **Actions → Browser package dry run** with the exact version in
`browser/package.json`. This produces a downloadable archive and size comparison
without publishing. For a local run, follow the [browser development instructions](../browser/README.md#development)
and run `npm run release:check --prefix browser`.
