# Run the parcel workflows

These workflows have no schedule. Dispatch them from the Actions tab on
`main`. All writes share the `parcels-bucket` concurrency group. Wait for
one operation to finish before dispatching the next. GitHub may replace a
pending job with a later one even when running jobs cannot be cancelled.

## Prepare access

1. Turn on private reporting and notifications. Rehearse a synthetic request
   and removal before approving a real release. Follow the
   [removal procedure](parcel-removal.md). Keep the private list outside Git.
2. Create the public release bucket on its own HTTPS domain and a token that
   can read, write and delete objects in that bucket only. On Cloudflare, add a
   cache rule that bypasses the cache for the hostname, or removed stores can
   stay available. No staging bucket is needed: harvests are passed on as
   encrypted artifacts. Test byte ranges, strong ETags and deletion with
   synthetic data, then empty the bucket so that no synthetic release ID
   enters the real pointer. Confirm a mirror can delete within 72 hours
   before adding it.
   Browsers read a release only if the bucket allows cross-origin reads
   ([ADR 0113](adr/ADR/0113.md)). On Cloudflare R2 this is the bucket's CORS policy:

   ```json
   [{
     "AllowedOrigins": ["*"],
     "AllowedMethods": ["GET", "HEAD"],
     "AllowedHeaders": ["Range", "If-Range", "If-Match", "If-None-Match"],
     "ExposeHeaders": ["ETag", "Content-Length", "Content-Range", "Accept-Ranges"],
     "MaxAgeSeconds": 3600
   }]
   ```
3. In Settings → Environments, create `parcels`, limit deployments to
   `main` and require a human reviewer. Set environment secrets
   `PARCELS_S3_ENDPOINT`, `PARCELS_S3_BUCKET`, `AWS_ACCESS_KEY_ID`,
   `AWS_SECRET_ACCESS_KEY` and `PARCELS_PUBLIC_BASE`. The last is the
   public HTTPS base URL. Keep all secrets out of repository variables.
4. Generate an RSA certificate and private key on a trusted machine in
   a private directory outside the checkout. Use a new pair for staging.
   Set repository **variable** `PARCELS_STAGING_CERTIFICATE` to the public
   PEM certificate. Put the matching PEM key only in the environment
   **secret** `PARCELS_STAGING_KEY`. Submit only the lowercase 64-digit SHA256 fingerprint of the certificate in
   `parcels/staging-certificate.sha256` for review. Harvest refuses a different key. Rotate both together and reharvest after rotation.

   ```sh
   umask 077
   openssl req -x509 -newkey rsa:3072 -nodes -days 365 -subj /CN=parcel-staging \
     -keyout staging.key -out staging.crt
   openssl x509 -in staging.crt -outform DER | sha256sum
   ```

5. Set environment secret `PARCELS_SUPPRESSION_CSV` to the private CSV
   with a `key` header. Use the literal `EMPTY` only after confirming
   there are no active requests. A missing secret fails. Owner hashes
   require the local full profile. Resolve those privately to keys for
   every affected vintage before using Actions. Never put a key or hash
   in a workflow input. If the list exceeds the secret limit, run the
   stages privately with the complete list.
6. A maintainer reviews the grants, terms, redactions and all supporting
   tables, then records verification and the licence review date in Git.
   Do not approve a harvest or publication until these steps are complete.

## Make the first release

1. Run **parcels-check** for the offline tests. **parcels-probe** reads
   metadata and writes a summary. Leave its input blank for the catalogue
   or name the records to check. A fresh runner has no previous fetch to
   compare. Review next-vintage availability and terms before harvesting.
2. Dispatch **parcels-harvest** with up to 20 comma-separated US geometry
   record IDs. Each job prepares boundaries, fetches the record and its
   tables, conforms, stamps and writes both profiles. It checks public
   files against the full files and private decisions. It removes owner
   names and seals only public partitions and area names for one day.
   Nothing from the full profile or private decisions goes in an artifact,
   cache or log. This job has no bucket or decryption credentials.
3. Check the harvest result and commit. Dispatch **parcels-release** with
   its numeric Actions run ID. A change to main requires a fresh harvest.
   Approve only a complete selection. Each release replaces the previous
   catalogue. The protected job authenticates the artifacts, applies
   suppression, builds with the default gate and publishes the pointer
   last. Verify the public manifest, owner null counts and HTTPS area
   import from a clean machine. Stop on any failed check.
4. Dispatch **parcels-stores** with comma-separated selectors such as
   `us/county/55025`. Use place cuts for oversized counties. Choose up to
   200 areas per batch. Use smaller batches when approval or build time
   could exceed the one-day artifact lifetime. The protected matrix builds
   parcels and stack-lead adjacency only, with Relate 1.7.0. Approve the
   catalogue after checking the selection. Review the archive credits,
   memory measurements and the current release ID before announcing it.
   The job summary lists measured open memory and the planning estimate in
   bytes. Investigate warnings privately before approving publication.
5. Wait for the catalogue job to finish. Verify the expected areas and
   archive digests in `stores.json`. Repeat step 4 for each remaining batch
   on the same release. A batch replaces only its selected areas. The job
   downloads and checks earlier archives and preserves their entries. It
   needs room for the release, earlier stores and the new batch. A missing
   archive, failed check or changed index stops the job. Inspect the
   origin and retry the same batch after resolving the problem. Start
   with a fresh selection after a release change or withdrawal.

## Handle a removal

Update the protected list first. Run **parcels-withdraw** immediately
and approve the environment. Missing credentials, an empty list or no
removal fails the job. Inspect the pointer and origin after any failure,
including partial deletes. Resolve historical matches privately. Purge
host caches, confirm deletion with mirrors, and rebuild stores from the
replacement release. Verify that a fresh download omits every affected
parcel before closing the private report. Never publish an advisory.

When every remaining parcel is removed, verify that the pointer has a null
release, no manifest fields and the complete list of withdrawn IDs. Check
that readers stop there, refresh the catalogue and keep the pointer in place.
A replacement retires previous releases and their stores at the origin.
Verify their removal and purge caches and mirrors after routine replacements
too. If a deletion fails, repeat the same operation to finish it. A retry
with nothing left to delete correctly fails the workflow's removal check.
Do not interpret that failure as proof that a previous attempt succeeded.
Check the origin and the private request.
