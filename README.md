# pengegave

Pakk inn en QR-kode i stedet for en konvolutt. Når mottakeren skanner koden og pakker opp gaven, får giveren et varsel og vippser beløpet med ett trykk.

Ingen penger går gjennom pengegave.eu, og tjenesten lagrer ingen telefonnumre. Den sier bare fra til giveren at gaven er åpnet.

> Status: tidlig utvikling. API, spleis, Web Push og mottakersiden fungerer; giver-appen er ikke laget ennå.
> Pengegave er et uavhengig prosjekt og har ingen tilknytning til Vipps MobilePay.

## Kom i gang

Krever PostgreSQL (se `CLAUDE.md` for en Docker-kommando).

```sh
export DATABASE_URL=postgres://pengegave:pengegave@localhost:5432/pengegave
cargo run      # http://localhost:3000
cargo test
```

Se [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for flyt, datamodell og API.

## Lisens

MIT
