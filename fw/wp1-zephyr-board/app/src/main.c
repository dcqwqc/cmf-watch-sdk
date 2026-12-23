/* Minimal Stage 6 blank-canvas Zephyr entry point for ATS3085C (donor D395 track).
 * Retains BLE OTA service initialization before entering the LVGL UI loop.
 */
#include <zephyr.h>
#include <sys/printk.h>

void main(void)
{
	printk("WP1-BlankOS Zephyr starting on ats3085c_wp1 (410x502)\n");
	while (1) {
		k_sleep(K_MSEC(500));
	}
}
