# Ask for a parcel, a name or a source to be removed

Use this guide to have a parcel left out of this project's published parcel files, or to have an
agency's data withdrawn. [What we publish and why](parcel-data-policy.md) is a separate page.

**Private reporting is open.** This project has not published a parcel release yet.
The steps below describe how we plan to handle removals. The
maintainer accepted the [policy](adr/ADR/0086.md) on 2027-01-02.

## Before you start

- **Keep your request private.** Leave names, addresses and parcel numbers out of the report
  title. Do not post your request in a public issue, discussion, pull request or comment.
- You need a GitHub account. We have no route without one yet. Someone you trust can send the
  request for you from theirs.
- The person who submits the report, project maintainers and anyone they invite to the
  report can read it.
- We can change only our own files. To change the county's or agency's website, ask that office.

## Remove a parcel

1. Find the **parcel number** and the **county** or other office that gave it. The number is on
   your tax bill or assessment notice. If you cannot find it, use the address of the property.
2. Open the [private report form](https://github.com/johnymontana/spatially-relate/security/advisories/new).
   Use **Parcel removal** as the title. Under **Type of request**, choose **Parcel or address removal**.
3. In **Request details**, give the number or address, the county or issuing authority,
   the state or province if applicable, and the country. If you know the release ID,
   you can put it in **Additional information**.
4. Submit the report. If GitHub offers to start a temporary private fork, leave it unchecked.

You need not say why you ask or prove who you are.

### If you want every parcel under a name removed

Use the same **Parcel removal** title and choose **Owner name removal**. In **Request details**,
give the owner's name exactly as the office prints it and the county or issuing authority.
We look for that name each time we build a release. This can also catch a parcel that
gets a new number, but [not always](#what-we-cannot-do).

### If the name of an organisation should go

Choose **Owner name removal** for an organisation too. We remove the whole parcel.

### What not to send

Leave the following out of the private report.

- A copy of an identity document, a social security or national insurance number, or a date of
  birth.
- A court order, a police report, or the details of a threat.
- The names of other people who live there.
- Passwords, access tokens or other credentials.

## What happens next

1. A maintainer reads the report and answers in it. If the parcel cannot be found, they ask.
2. The parcel goes on a private list. Every parcel with the same number goes with it. Several
   flats can share one number. Later releases leave that number out.
3. We replace the release without waiting for the next planned one. If no parcels
   remain, the catalogue says there is no current release.
4. We retire previous releases and their ready-made databases after the change.
   We remove any copies on mirrors that we control.
5. A maintainer tells you in the report that this is done and closes it. We never publish a
   removal report as a security advisory or request a CVE for it.

The closed report stays on GitHub. The person who submitted it and the maintainers can
still read it.

### What we cannot do

- **We cannot promise that the parcel stays out for good.** Our list holds its number. If the
  office renumbers the parcel, splits it or merges it with another, it can appear again under the
  new number. Adding the owner's name catches this only where the office still gives us that name
  in the same form. It does not help where the office hides the name, spells it differently or
  gives us no names at all. If you see the parcel again, send a new report.
- We cannot recall copies that other people downloaded. Someone who holds an old copy and a new
  one can compare them and see that a parcel is missing. We do not say which parcels were removed,
  or why.

## How long it takes

<!-- The one place that states the response time. Other pages link here. -->

Within 72 hours of a valid removal request, we acknowledge it and remove the parcel or name
from the current release on our server. We check that the catalogue reflects the change,
delete affected releases and their stores, request a cache purge and contact
mirror operators. A maintainer checks the results and rebuilds stores separately.
The withdrawal command cannot clear caches, contact a mirror, rebuild stores
or remove a copy already downloaded. Report any remaining public copy privately.

Some laws set a time of their own for some people. If one applies to you, say in the report that
you ask under it, and name the law. You need not explain more.

## Withdraw a source

This part is for an agency or another publisher whose data we use.

1. Open the same [private report form](https://github.com/johnymontana/spatially-relate/security/advisories/new).
2. Use **Source withdrawal** as the title and choose **Source withdrawal** under **Type of request**.
3. In **Request details**, give the dataset name and URL, your office's name, your role and
   a public page where we can verify both. Explain whether the problem concerns the terms,
   part of the data or our use of the whole dataset. If we have the terms wrong, give the
   correct licence or terms.
4. Submit the report without any list of protected owners. For individual parcels, give
   their numbers and issuing authority as described [above](#remove-a-parcel).

What we do depends on the terms we recorded for your source.

| Your terms | What we do |
| --- | --- |
| A disclaimer and no licence (class presumed) | We remove the source when you ask |
| We misread the terms | We correct the class, and remove the data when the terms do not allow it |
| An explicit licence | The maintainer looks at the request and answers it |

The same process applies when a source leaves. We retire the old releases and
remove the source from the current one. The [response time](#how-long-it-takes) is the same.

If you only want to correct a credit line or a link, and no person is involved, a
[public issue](https://github.com/johnymontana/spatially-relate/issues/new) is fine.
