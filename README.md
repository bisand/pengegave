# pengegave

Pakk inn en QR-kode i stedet for en konvolutt. Når mottakeren skanner koden og pakker opp gaven, får giveren et varsel og vippser beløpet med ett trykk.

Ingen penger går gjennom pengegave.eu, og tjenesten lagrer ingen telefonnumre. Den sier bare fra til giveren at gaven er åpnet.

> Status: tidlig utvikling. API-et fungerer; nettsidene og push-varslene er ikke laget ennå.
> Pengegave er et uavhengig prosjekt og har ingen tilknytning til Vipps MobilePay.

## Kom i gang

```sh
cargo run      # http://localhost:3000
cargo test
```

Se [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for flyt, datamodell og API.

## Lisens

MIT
