# Oxid · Your first program

[繁體中文](START_ZH.md) · [日本語](START_JP.md) · [Offline installation](OFFLINE.md)

Oxid runs scripts and builds native programs. Try the same calculation both ways.
After installation, run `oxid --version` and check that the version matches this guide.

## Calculate an order total

Save this script as `order.ox`. It reads a JSON record and multiplies three items by their unit price of 14.

```oxid
fun main() {
    const order = json_parse("{\"items\":3,\"price\":14}");
    say order.items * order.price;
}
```

Run `oxid run order.ox`. It prints `42`. Change the quantity to `4` and run it again to get `56`.

## Use checked integer types

Create a project in a new directory.

```sh
oxid new total --edition typed-preview
cd total
```

Replace `src/main.ox` with the following code. Each `i32` is a signed 32-bit integer.
The arrow gives the return type.

```oxid
fn total(items: i32, price: i32) -> i32 {
    return items * price;
}

fn main() -> i32 {
    return total(3, 14);
}
```

```sh
oxid check
oxid fmt --check
oxid test
oxid run --entry-mode=result
```

These commands check types and formatting, run the generated smoke test and print the return value `42`.
Try replacing `3` with `true`. Run `oxid check` to see where the types disagree, then restore `3`.

## Build a native executable

[Set up LLVM](OFFLINE.md#optional-tools), then run `oxid doctor --native` and
`oxid build --profile release` inside the project. The executable is in `.oxid/bin`.
In the default process mode, this program returns `42` as its exit status.
Use `oxid run --entry-mode=result` to display the number instead.
