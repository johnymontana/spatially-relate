# What parcel data we publish, and why

A **parcel** is one piece of land as a land or tax office records it. This project plans to
collect parcel records that agencies already publish, put them in one common form, and offer
them as free files. This page explains what those files will hold, what they will never hold
and why.

**No parcel file has been published yet.** This is the policy for when one is. It is proposed,
and the maintainer still has to accept it. It is not legal advice.

## In short

- We never publish the name of a person who owns land.
- We publish an organisation's or a public body's name only when the name itself shows what it
  is, and not before a legal review.
- We publish only data whose terms allow it or, after that review, do not forbid it.
- Anyone can [ask for a parcel to be removed](parcel-removal.md). They need not say why.

## What a parcel record holds

| Item | Published |
| --- | --- |
| Boundary or location, parcel number, and the codes of the county, town and census area | Yes |
| Address of the property | Yes, where the agency publishes it. Never in files of UK sale prices |
| Land use, assessed value, tax, size, year built | Yes, where the agency publishes it |
| Date and price of the last sale | Yes, where the agency publishes it. In the UK only after the legal review |
| Kind of owner: government, company, individual or unknown | Yes, for every parcel whose source names owners or states a kind |
| Name of an organisation or public body | After the legal review |
| Name of a person | **Never** |
| Owner's mailing address, second owner | **Never** |

So a home appears with its address, value and last sale, and its owner as "individual". The
same record at the county may still show the name.

## Why no person's name

Many counties already show owners' names. They answer one search at a time. A free file of
millions of parcels is different: it would let anyone list the homes of a person across whole
states. Some people, such as judges, police officers and victims of abuse, can be harmed by
that. Several US states and the federal government have laws about it, and British and Canadian
privacy law applies to personal data even when it is public.

The kind of owner still answers many public questions, such as how much of a town companies
own.

## How we tell an organisation from a person

A computer reads the name. It counts a name as a company only when it ends in a form such as
LLC, Inc or Ltd, and as a public body only when it reads like "City of" or "School District".
Everything else counts as an individual. That includes family trusts and estates, because they
often carry a person's name.

The rule is careful and not perfect. A company can be named after its owner, as in "Jordan
Example Plumbing, Inc." That is why organisations' names wait for a legal review, and why we
will first measure how many people's names slip through.

When an agency has hidden a name, we keep it hidden. We do not look for it elsewhere.

## Which sources we use

A person reads the terms of each source and puts it in one of five classes.

| Class | What the agency says | What we do |
| --- | --- | --- |
| Open | Anyone may use the data, without conditions | Publish it |
| Attribution | Anyone may use it and must give credit | Publish it with the credit |
| Share-alike | Anyone may use it, and what is made from it must carry the same terms | Publish it in separate files |
| Presumed | A disclaimer, but no licence. Nothing forbids passing the data on | Publish it after the legal review, marked as presumed. Remove it when the agency asks |
| Restricted | The data may not be passed on, sold or used commercially | Never publish it |

For a restricted source we publish instructions only, called a **recipe**. They say where the
data is and what its fields mean. People can then fetch it from the agency themselves, under the
agency's terms. The data never passes through us.

Each published file names its sources, their terms, the date we fetched them and the credit they
ask for.

## What comes first

1. **The first release** holds US sources with an explicit licence. It names no owner at all.
   Texas is planned for it, under the same rules. Florida is not in it for now. Its state
   publishes two texts that disagree, and the stricter one forbids copying. Until a person has
   settled which applies, Florida is a recipe only.
2. **After a legal review** we may add the names of organisations and public bodies, sources of
   the class presumed, and UK sale prices without addresses.

Names of people and restricted sources are in no later step.

The program that builds a release keeps to the first step unless it is told otherwise. It leaves
out every owner name and refuses sources of the class presumed and sources outside the US. It
always refuses a restricted source, and one whose terms nobody has signed off.

It does not check everything. Two gaps in the files are open, and we will settle both before the first release:

- **A hidden address can come back.** When an agency leaves the address of a property blank,
  another source that we combine with it can fill it in.
- **A name can stand where it does not belong.** An agency may have written an owner's name in the
  address or in the description of the land use. We copy those fields and do not search them for
  names. If you find one, [ask for the parcel to be removed](parcel-removal.md).

We also plan ready-made databases, each for one county or city. The same rules hold for them,
and they leave out share-alike parcels. Each says how much memory it needs.

## What the data must not be used for

The data is not a consumer report. It must not be used to decide about credit, employment,
insurance or tenancy. Some states also forbid using lists of names and addresses from public
records to sell to people.

It is no proof of ownership or of a boundary. It is a copy made on a certain day. For the
current record, and to correct a mistake, go to the agency. We copy what it publishes, so a
correction there reaches a later release.

## When something has to go

A release does not change once it is out. So that we can still remove a parcel, we make a new
release without it and delete the old ones that hold it. We keep a private list of removed
parcels and leave them out of later releases. A parcel that the agency gives a new number [can
come back](parcel-removal.md#what-we-cannot-do), and then has to be reported again. The list would
itself point to the people it protects. It is never published.

We cannot recall copies that others have already downloaded, and we cannot change the agency's
own website.

- [Ask for a parcel or a source to be removed](parcel-removal.md)
- [The decision behind this page](adr/ADR/0086.md), with the laws it responds to
- [The exact fields of a parcel file](../parcels/schema/parcel.md) and [of a release](../parcels/schema/release.md)
