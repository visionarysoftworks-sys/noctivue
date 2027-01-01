/* 8 threads hammer the allocator, ARC handles, statics, strings and lists. */
#include <windows.h>
#include <stdio.h>
#include <stdint.h>
typedef int64_t i64;
extern i64 noctivue_rt_arc_alloc(i64), noctivue_rt_arc_load(i64), noctivue_rt_static_load(i64);
extern void noctivue_rt_arc_retain(i64), noctivue_rt_arc_release(i64), noctivue_rt_static_store(i64,i64);
extern i64 noctivue_rt_str_from_int(i64), noctivue_rt_str_concat(i64,i64), noctivue_rt_string_eq(i64,i64);
extern i64 noctivue_rt_alloc(i64), noctivue_rt_list_append(i64,i64), noctivue_rt_list_get(i64,i64), noctivue_rt_string_to_cstr(i64);
extern void noctivue_rt_cstr_free(i64);
void noctivue_main(void){}
static volatile long bad=0; static i64 shared;
static DWORD WINAPI work(void*p){
  i64 id=(i64)(intptr_t)p;
  for(int round=0;round<20;round++){
    i64 h[300]; for(int i=0;i<300;i++) h[i]=noctivue_rt_arc_alloc(id*100000+i);
    for(int i=0;i<300;i++){ noctivue_rt_arc_retain(shared); if(noctivue_rt_arc_load(h[i])!=id*100000+i) InterlockedIncrement(&bad); noctivue_rt_arc_release(shared); noctivue_rt_arc_release(h[i]); }
    i64 l=noctivue_rt_alloc(8); for(int i=0;i<200;i++) l=noctivue_rt_list_append(l,id+i);
    for(int i=0;i<200;i++) if(noctivue_rt_list_get(l,i)!=id+i) InterlockedIncrement(&bad);
    for(int i=0;i<500;i++){ i64 a=noctivue_rt_str_from_int(id*1000+i), b=noctivue_rt_str_concat(a,a), c=noctivue_rt_str_concat(a,a);
      if(!noctivue_rt_string_eq(b,c)) InterlockedIncrement(&bad); noctivue_rt_cstr_free(noctivue_rt_string_to_cstr(b)); }
    noctivue_rt_static_store(1000+id,round); if(noctivue_rt_static_load(1000+id)!=round) InterlockedIncrement(&bad);
  }
  return 0;
}
int main(void){
  shared=noctivue_rt_arc_alloc(1); HANDLE t[8];
  for(int i=0;i<8;i++) t[i]=CreateThread(0,0,work,(void*)(intptr_t)(i+1),0,0);
  WaitForMultipleObjects(8,t,TRUE,INFINITE);
  noctivue_rt_arc_load(shared); printf("threads: %ld failures\n",bad); return bad!=0;
}
