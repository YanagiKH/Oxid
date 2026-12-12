# Sequence training

Train a recurrent neural network to track two moving averages. One responds quickly to the latest reading. The other gives earlier readings more weight.

From this directory, build the Linux executable and train for 500 updates.

```sh
oxid lock --offline
oxid build --frozen --profile release
.oxid/bin/sequence-training 500 first.rnn
```

Continue from the saved weights for another 1,500 updates.

```sh
.oxid/bin/sequence-training 1500 second.rnn first.rnn
```

The program prints the mean squared error after training. With 2,000 updates, expect about 0.0000009. Each command needs a new output path. Keep the previous file until the new command succeeds.

## Try new readings

Pass four whole numbers from 0 to 100, oldest first. The model estimates both averages on the same scale without changing the checkpoint.

```sh
.oxid/bin/sequence-training predict second.rnn 10 90 50 30
```

The fast average should be about 36.2 and the slow average about 30.7.

## How it learns

Each batch contains all 16 four-bit sequences. The model starts with two zero hidden values per sequence. At each step it combines the observation and a bias with the previous hidden state, then applies ReLU. A linear layer maps the final state to the two averages.

The target averages start at zero and retain 25% and 75% of their previous values. The model learns both from examples. All four steps share the same input and recurrent weights. Automatic differentiation accumulates their gradients through time before one full-batch SGD update at a learning rate of 0.2.

Each checkpoint stores the 12 weights, total update count, final training loss and a checksum. The training data, initial weights and learning rate are fixed. The executable runs without Python, training frameworks or source files.
