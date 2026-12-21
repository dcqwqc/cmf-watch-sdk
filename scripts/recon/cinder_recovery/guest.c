/* Isolated WP2 QEMU recovery entry. Synthetic MMIO only. */
#include <stdint.h>
#define REG (*(volatile uint32_t *)0x400fffb0)
#define FLASH ((volatile const uint8_t *)0x11000000)
#define PAGE ((volatile uint8_t *)0x2ff70000)
#define PLAN (FLASH+0x2b0000)
static uint32_t crc(volatile const uint8_t *p,unsigned n){
 uint32_t v=~0u;
 while(n--){ v^=*p++;for(int i=0;i<8;i++)v=(v>>1)^((0u-(v&1))&0xedb88320u); }
 return ~v;
}
static void finish(unsigned code){REG=code<<24;for(;;){}}
static int matches(unsigned a,volatile const uint8_t *src){
 for(unsigned i=0;i<4096;i++)if(FLASH[a+i]!=src[i])return 0;
 return 1;
}
#include "table.inc"
static int tables(void){
 for(unsigned i=0;i<4096;i++)if(FLASH[4096+i]!=table[i]||FLASH[12288+i]!=table[i])return 0;
 return 1;
}
#ifdef MAP_CRC
#define BLOCK (*(volatile uint32_t *)0x400fffac)
#define BUFFER ((volatile uint8_t *)0x2ff72000)
static void compact(void){
 volatile const uint32_t *map=(volatile const uint32_t *)(FLASH+0x10000);
 if(crc((volatile const uint8_t *)map,2560*8)!=MAP_CRC)finish(4);
 /* Check all sources before changing the first destination sector. */
 for(unsigned pass=0;pass<2;pass++)for(unsigned k=0;k<2560;k++){
  unsigned i=(k+1)%2560, src=map[2*i], expected=map[2*i+1];
  if(src>=16128)finish(4);
  if(pass){
   BLOCK=0x1000000|(16128+i);
   if(crc(BUFFER,4096)==expected)continue;
  }
  BLOCK=0x1000000|src;
  if(crc(BUFFER,4096)!=expected)finish(4);
  if(pass){
   BLOCK=0x2000000|(16128+i);
   BLOCK=0x1000000|(16128+i);
   if(crc(BUFFER,4096)!=expected)finish(4);
  }
 }
}
#endif
void run(void){
 if(crc(FLASH+0x24000,0x28c000)==PREFIX_CRC && tables())goto clean;
 if(crc(PLAN,COUNT*4100)!=PLAN_CRC)finish(4);
#ifdef MAP_CRC
 compact();
#endif
 for(unsigned i=0;i<COUNT;i++){
  volatile const uint8_t *p=PLAN+4100*i;
  unsigned a=*(volatile const uint32_t *)p;
  if((a&4095)||!(a==4096||a==12288||(a>=0x24000&&a<0x2b0000)))finish(4);
  p+=4;
  if(matches(a,p))continue;
  REG=0x1000000|a;
  for(unsigned j=0;j<4096;j+=256){
   for(unsigned k=0;k<256;k++)PAGE[k]=p[j+k];
   REG=0x2000000|(a+j);
  }
  if(!matches(a,p))finish(4);
 }
clean:
 if(!tables() || crc(FLASH+0x24000,0x28c000)!=PREFIX_CRC)finish(4);
 for(unsigned a=0x2b0000;a<0x2b0000+COUNT*4100;a+=4096){
  for(unsigned k=0;k<4096;k++)if(FLASH[a+k]!=255){REG=0x1000000|a;break;}
 }
 if(crc(FLASH+0x24000,3452928)!=APP_CRC)finish(4);
 REG=3u<<24;
 *(volatile uint32_t *)0xe000ed08=0x10000200;
 __asm__ volatile("dsb\n isb\n ldr r0,=0x10000200\n ldr r1,[r0]\n msr msp,r1\n ldr r1,[r0,#4]\n bx r1":::"r0","r1","memory");
 __builtin_unreachable();
}
__attribute__((section(".vectors"),used)) const uintptr_t vectors[] = {0x2ff90000,(uintptr_t)run};
