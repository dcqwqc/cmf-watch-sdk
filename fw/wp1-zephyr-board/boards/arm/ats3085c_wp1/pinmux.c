/* Clean-room Actions ATS3085C pinmux table for CMF Watch Pro 1 (D395).
 * Verified from live 11.0.0.57 boot initialization log (docs/zephyr-wp1-port.md).
 */
#include <stdint.h>

struct ats3085c_pinmux_entry {
	uint8_t pin;
	uint32_t ctl_reg;
};

const struct ats3085c_pinmux_entry wp1_d395_pinmux[] = {
	/* UART_0 console */
	{ 28, 0x4125u }, { 29, 0x4125u },
	/* UART_2 AG3352 GPS */
	{ 53, 0x4127u }, { 54, 0x4127u },
	/* SPI_0 4-line 32 MiB external NOR */
	{  0, 0x3021u }, {  1, 0x3021u }, {  2, 0x3021u }, {  3, 0x3021u },
	{  6, 0x3821u }, {  7, 0x3821u },
	/* System / clock control */
	{ 20, 0x303cu },
	/* I2CMT_0 STK8321 accelerometer (0x1F) */
	{ 49, 0x311au }, { 50, 0x311au },
	/* I2CMT_1 VC9202 optical PPG (0x33) */
	{ 51, 0x311bu }, { 52, 0x311bu },
	/* I2C_0 CST820 / CHSC1716 touch */
	{ 24, 0x3808u }, { 25, 0x3808u },
	/* LCDC QSPI 410x502 ICNA3310 AMOLED */
	{ 30, 0x7813u }, { 34, 0x7013u },
	{ 14, 0x7013u }, { 15, 0x7013u }, { 16, 0x7013u }, { 17, 0x7013u },
};

const unsigned int wp1_d395_pinmux_count =
	sizeof(wp1_d395_pinmux) / sizeof(wp1_d395_pinmux[0]);
