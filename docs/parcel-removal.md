# Ask for a parcel, a name or a source to be removed

Use this guide to have a parcel left out of this project's published parcel files, or to have an
agency's data withdrawn. [What we publish and why](parcel-data-policy.md) is a separate page.

**The route below is not open yet.** Nothing has been published, so there is nothing to remove.
Private reporting is still switched off, and the link in step 2 does not work until the
maintainer switches it on. That has to happen before the first release. The steps are a proposal
until the maintainer accepts [the policy](adr/ADR/0086.md).

## Before you start

- **Everything in a public place stays public.** Do not put your request in a GitHub issue, a
  discussion, a pull request or a comment.
- You need a GitHub account. We have no route without one yet. Someone you trust can send the
  request for you from theirs.
- We can change only our own files. To change the county's or agency's website, ask that office.

## Remove a parcel

1. Find the **parcel number** and the **county** or other office that gave it. The number is on
   your tax bill or assessment notice. If you cannot find it, use the address of the property.
2. Open the [private report form](https://github.com/johnymontana/spatially-relate/security/advisories/new).
   Only you, the maintainers of this project and people they add can read what you send.
3. Fill in the form. It is made for software faults, so some of its questions will not fit:
   - As the title, write "Parcel removal". Do not put a name or an address there.
   - In the main text, paste the lines below and fill them in.
   - Where the form insists on an answer that does not apply, write "Parcel removal".

   ```text
   Country and state or province:
   County, town or office that gave the number:
   Parcel number (or the address):
   Where you saw it (a file, a store or a release id, if you know):
   ```

4. Submit it. Do not start a "temporary private fork" if the form offers one.

You need not say why you ask or prove who you are.

### If you want every parcel under a name removed

Add one line to the private report: the owner's name exactly as the office prints it, and the
county. We then look for that name each time we build a release. This can also catch a parcel that
gets a new number, but [not always](#what-we-cannot-do).

### If the name of an organisation should go

Send the same report. We cannot take out a name and keep the parcel, so the whole parcel goes.

### What not to send

Do not send any of these, even in the private report:

- A copy of an identity document, a social security or national insurance number, or a date of
  birth.
- A court order, a police report, or the details of a threat.
- The names of other people who live there.

## What happens next

1. A maintainer reads the report and answers in it. If the parcel cannot be found, they ask.
2. The parcel goes on a private list. Every parcel with the same number goes with it. Several
   flats can share one number. Later releases leave that number out.
3. We replace the release without waiting for the next planned one. If no parcels
   remain, the catalogue says there is no current release.
4. We retire previous releases and their ready-made databases after the change.
   We remove any copies on mirrors that we control.
5. A maintainer tells you in the report that this is done and closes it. They never publish it.

The closed report stays on GitHub, where you and the maintainers can still read it.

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

We act within 72 hours of a valid report: we acknowledge it and remove the parcel or name from the
current release at the project origin. We check that the pointer has changed,
delete affected releases and their stores, request a cache purge and contact
mirror operators. A maintainer checks the results and rebuilds stores separately.
The withdrawal command cannot clear caches, contact a mirror, rebuild stores
or remove a copy already downloaded. Report any remaining public copy privately.

No release exists yet, so there is nothing to remove today.

Some laws set a time of their own for some people. If one applies to you, say in the report that
you ask under it, and name the law. You need not explain more.

## Withdraw a source

This part is for an agency or another publisher whose data we use.

1. Open the same [private report form](https://github.com/johnymontana/spatially-relate/security/advisories/new).
2. Use "Source withdrawal" as the title, and send:
   - the name of the data set and its web address,
   - the name of your office, your role and a public page on which we can check them,
   - what is wrong: the terms, a part of the data, or the use as a whole,
   - the licence or the terms that apply, if we have them wrong.
3. Do not send a list of protected owners. If some parcels should go, send their numbers as
   described [above](#remove-a-parcel).

What we do depends on the terms we recorded for your source:

| Your terms | What we do |
| --- | --- |
| A disclaimer and no licence (class presumed) | We remove the source when you ask |
| We misread the terms | We correct the class, and remove the data when the terms do not allow it |
| An explicit licence | The maintainer looks at the request and answers it |

The same process applies when a source leaves. We retire the old releases and
remove the source from the current one. The [response time](#how-long-it-takes) is the same.

If you only want to correct a credit line or a link, and no person is involved, a
[public issue](https://github.com/johnymontana/spatially-relate/issues/new) is fine.
