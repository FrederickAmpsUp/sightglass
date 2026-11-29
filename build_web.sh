#!/bin/sh
wasm-pack build --debug --target web --no-gitignore
cp -r assets/ pkg/
