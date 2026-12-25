/* Private ABI of libkeyveil_plugin_pkcs11, linked only into the clients. */
#include <stdbool.h>
#include <stddef.h>

bool keyveil_piv_pin(char *out, size_t capacity, int remaining);
bool keyveil_pkcs11_pin(char *out, size_t capacity, const char *module,
                        bool context, unsigned long flags, unsigned long min, unsigned long max);

void *keyveil_touch_start(unsigned char policy);
void keyveil_touch_stop(void *notice, bool success);
