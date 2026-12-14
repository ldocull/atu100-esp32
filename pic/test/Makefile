# Host tests for the PIC firmware: build and run with gcc on a PC (no XC8 needed).
CC ?= gcc
CFLAGS = -std=c99 -Wall -Wno-unknown-pragmas -Wno-main -I. -I../src
OUT = build

all: $(OUT)/uart_sim $(OUT)/protocol_test
	./$(OUT)/uart_sim
	./$(OUT)/protocol_test

$(OUT)/uart_sim: uart_sim.c ../src/uart.c ../src/uart.h xc.h | $(OUT)
	$(CC) $(CFLAGS) -o $@ uart_sim.c ../src/uart.c

$(OUT)/protocol_test: protocol_test.c ../src/main.c ../src/atu.c ../src/atu.h xc.h | $(OUT)
	$(CC) $(CFLAGS) -o $@ protocol_test.c ../src/atu.c

$(OUT):
	mkdir -p $(OUT)

clean:
	rm -rf $(OUT)

.PHONY: all clean
