#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <math.h>
typedef int64_t i64; typedef struct{const unsigned char*d; i64 n;} S;
extern i64 noctivue_rt_str_from_float(double), noctivue_rt_str_from_int(i64), noctivue_rt_str_from_parts(const void*,i64), noctivue_rt_str_concat(i64,i64), noctivue_rt_string_eq(i64,i64), noctivue_rt_strlen(i64), noctivue_rt_string_push(i64,i64), noctivue_rt_string_pop(i64), noctivue_rt_str_from_bool(char), noctivue_rt_str_from_char(int), noctivue_rt_str_from_str(i64);
extern i64 noctivue_rt_alloc(i64), noctivue_rt_list_get(i64,i64), noctivue_rt_list_append(i64,i64), noctivue_rt_arc_alloc(i64), noctivue_rt_arc_load(i64), noctivue_rt_static_load(i64), noctivue_rt_checked_sdiv(i64,i64), noctivue_rt_checked_srem(i64,i64), noctivue_rt_checked_udiv(i64,i64), noctivue_rt_checked_urem(i64,i64), noctivue_rt_string_to_cstr(i64), noctivue_rt_char_eq(i64,i64), noctivue_dashboard_echo(i64), noctivue_dashboard_arith(i64,i64), noctivue_rt_http_get(i64), noctivue_rt_http_post(i64,i64), noctivue_rt_http_server_start(i64);
extern void noctivue_rt_arc_retain(i64), noctivue_rt_arc_release(i64), noctivue_rt_static_store(i64,i64), noctivue_rt_cstr_free(i64), noctivue_rt_print(i64), noctivue_rt_io_write(i64), noctivue_rt_io_writeln(i64), noctivue_rt_panic(i64,int), noctivue_rt_div_by_zero(void), noctivue_rt_sleep_ms(i64), noctivue_rt_env_set(i64,i64), noctivue_rt_log_emit(i64,i64), noctivue_rt_http_server_serve(i64), noctivue_rt_http_server_register(i64,i64,i64,i64), noctivue_rt_http_server_shutdown(i64);
extern int noctivue_rt_string_char_at(i64,i64); extern char noctivue_rt_fs_exists(i64), noctivue_rt_char_gt(i64,i64), noctivue_rt_char_le(i64,i64);
extern double noctivue_rt_frem(double,double);
void noctivue_main(void){}
static int fails=0, checks=0;
#define CK(c) do{checks++; if(!(c)){fails++; if(fails<20) printf("FAIL line %d\n",__LINE__);}}while(0)
static i64 L(const char*s){return noctivue_rt_str_from_parts(s,strlen(s));}
static int is(i64 h,const char*s){S*x=(S*)h; return x->n==(i64)strlen(s) && memcmp(x->d?x->d:(const unsigned char*)"",s,x->n)==0;}
static int trap(const char*k){
  if(!strcmp(k,"bounds")){i64 l=noctivue_rt_alloc(16); noctivue_rt_list_get(l,0);}
  if(!strcmp(k,"neg")){i64 l=noctivue_rt_alloc(16); noctivue_rt_list_get(l,-1);}
  if(!strcmp(k,"charat")) noctivue_rt_string_char_at(L("ab"),2);
  if(!strcmp(k,"sdiv0")) noctivue_rt_checked_sdiv(1,0);
  if(!strcmp(k,"urem0")) noctivue_rt_checked_urem(1,0);
  if(!strcmp(k,"panic")) noctivue_rt_panic(L("boom"),7);
  if(!strcmp(k,"panic0")) noctivue_rt_panic(L(""),1);
  if(!strcmp(k,"retain")) noctivue_rt_arc_retain(1234);
  if(!strcmp(k,"dblrel")){i64 h=noctivue_rt_arc_alloc(1); noctivue_rt_arc_release(h); noctivue_rt_arc_release(h);}
  if(!strcmp(k,"interior")){i64 h=noctivue_rt_arc_alloc(1); noctivue_rt_arc_load(h+8);}
  if(!strcmp(k,"static")) noctivue_rt_static_load(99);
  if(!strcmp(k,"sleep")) noctivue_rt_sleep_ms(-1);
  if(!strcmp(k,"char")) noctivue_rt_str_from_char(0xD800);
  if(!strcmp(k,"append0")) noctivue_rt_list_append(0,1);
  return 99;
}
int main(int argc,char**argv){
  if(argc>1) return trap(argv[1]);
  FILE*f=fopen("floats.txt","rb"); static char line[1200]; long n=0,bad=0;
  while(fgets(line,sizeof line,f)){ uint64_t b=strtoull(line,0,16); char*e=line+17; e[strcspn(e,"\r\n")]=0; double d; memcpy(&d,&b,8);
    i64 h=noctivue_rt_str_from_float(d); n++; if(!is(h,e)){bad++; if(bad<8){S*x=(S*)h; printf("float %016llx want %s got %.*s\n",(unsigned long long)b,e,(int)x->n,x->d);}} }
  printf("floats: %ld checked, %ld mismatched\n",n,bad);
  i64 mn=INT64_MIN;
  CK(is(noctivue_rt_str_from_int(0),"0")); CK(is(noctivue_rt_str_from_int(-42),"-42")); CK(is(noctivue_rt_str_from_int(mn),"-9223372036854775808")); CK(is(noctivue_rt_str_from_int(INT64_MAX),"9223372036854775807"));
  i64 v[]={0,1,-1,2,-2,7,-7,1000000007,INT64_MAX,mn};
  for(int i=0;i<10;i++)for(int j=0;j<10;j++){i64 a=v[i],b=v[j]; if(!b)continue;
    CK(noctivue_rt_checked_sdiv(a,b)==((b==-1)?(i64)(0-(uint64_t)a):a/b)); CK(noctivue_rt_checked_srem(a,b)==((b==-1)?0:a%b));
    CK((uint64_t)noctivue_rt_checked_udiv(a,b)==(uint64_t)a/(uint64_t)b); CK((uint64_t)noctivue_rt_checked_urem(a,b)==(uint64_t)a%(uint64_t)b);}
  double fv[]={5.5,-5.5,2.0,-2.0,1e300,3.3,1e-310,0.0,-0.0,INFINITY,7.0,0.1};
  for(int i=0;i<12;i++)for(int j=0;j<12;j++){double a=noctivue_rt_frem(fv[i],fv[j]), b=__builtin_fmod(fv[i],fv[j]); CK((isnan(a)&&isnan(b))||memcmp(&a,&b,8)==0);}
  CK(is(noctivue_rt_str_from_bool(1),"true")); CK(is(noctivue_rt_str_from_bool(0),"false"));
  CK(is(noctivue_rt_str_from_char(0x3bb),"\xce\xbb")); CK(is(noctivue_rt_str_from_char(0x1F980),"\xf0\x9f\xa6\x80")); CK(is(noctivue_rt_str_from_char('A'),"A"));
  i64 h=L("hello"); CK(noctivue_rt_str_from_str(h)==h); CK(is(noctivue_rt_str_concat(h,L("-42")),"hello-42")); CK(is(noctivue_rt_str_concat(L(""),L("")),""));
  CK(noctivue_rt_string_eq(L("same"),L("same"))==1); CK(noctivue_rt_string_eq(L("same"),L("sama"))==0); CK(noctivue_rt_string_eq(L(""),L(""))==1); CK(noctivue_rt_string_eq(0,h)==0); CK(noctivue_rt_string_eq(0,0)==1);
  CK(noctivue_rt_strlen(noctivue_rt_str_from_parts("abc\0def",7))==3); CK(noctivue_rt_strlen(h)==5); CK(noctivue_rt_strlen(0)==0);
  i64 u=L("A\xc3\xa9\xf0\x9f\x99\x82"); CK(noctivue_rt_string_char_at(u,0)=='A'); CK(noctivue_rt_string_char_at(u,1)==0xe9); CK(noctivue_rt_string_char_at(u,2)==0x1F642);
  i64 p=noctivue_rt_string_push(noctivue_rt_string_push(L(""),0x3bb),0x1F980); CK(is(p,"\xce\xbb\xf0\x9f\xa6\x80")); CK(is(noctivue_rt_string_pop(p),"\xce\xbb")); CK(is(noctivue_rt_string_pop(noctivue_rt_string_pop(p)),"")); CK(is(noctivue_rt_string_pop(L("")),""));
  i64 c=noctivue_rt_string_to_cstr(h); CK(strcmp((char*)c,"hello")==0); noctivue_rt_cstr_free(c); noctivue_rt_cstr_free(0); CK(noctivue_rt_string_to_cstr(0)==0);
  i64 rec=noctivue_rt_alloc(24); CK(rec%8==0 && ((i64*)rec)[0]==0 && ((i64*)rec)[2]==0);
  i64 l=noctivue_rt_alloc(8); for(i64 i=0;i<3000;i++) l=noctivue_rt_list_append(l,i*3); CK(*(i64*)l==3000); CK(noctivue_rt_list_get(l,2999)==8997);
  i64 l2=noctivue_rt_list_append(l,1); CK(*(i64*)l==3000 && *(i64*)l2==3001);
  static i64 hs[20000]; for(int i=0;i<20000;i++) hs[i]=noctivue_rt_arc_alloc(i*7);
  for(int i=0;i<20000;i++){noctivue_rt_arc_retain(hs[i]); noctivue_rt_arc_release(hs[i]); CK(noctivue_rt_arc_load(hs[i])==i*7);} for(int i=0;i<20000;i++) noctivue_rt_arc_release(hs[i]);
  i64 again=noctivue_rt_arc_alloc(5); CK(noctivue_rt_arc_load(again)==5);
  for(i64 i=0;i<100;i++) noctivue_rt_static_store(i*13,i); for(i64 i=0;i<100;i++) CK(noctivue_rt_static_load(i*13)==i); noctivue_rt_static_store(0,77); CK(noctivue_rt_static_load(0)==77);
  CK(noctivue_rt_char_eq(3,3)==1 && noctivue_rt_char_eq(3,4)==0); CK(noctivue_rt_char_gt(4,3)&&!noctivue_rt_char_gt(3,3)); CK(noctivue_rt_char_le(3,3)&&!noctivue_rt_char_le(4,3));
  CK(noctivue_dashboard_echo(9)==9 && noctivue_dashboard_arith(2,3)==5); CK(noctivue_rt_http_get(0)==0&&noctivue_rt_http_post(0,0)==0&&noctivue_rt_http_server_start(80)==0);
  noctivue_rt_http_server_serve(0); noctivue_rt_http_server_register(1,h,h,h); noctivue_rt_http_server_shutdown(1);
  CK(noctivue_rt_fs_exists(L("floats.txt"))); CK(noctivue_rt_fs_exists(L("."))); CK(!noctivue_rt_fs_exists(L("nope.bin"))); CK(!noctivue_rt_fs_exists(L("")));
  FILE*g=fopen("\x75\x6e\x69.txt","w"); fclose(g);
  noctivue_rt_env_set(L("NVRT_T"),L("v42 \xce\xbb")); { extern __declspec(dllimport) unsigned __stdcall GetEnvironmentVariableW(const wchar_t*,wchar_t*,unsigned); wchar_t w[32]; unsigned k=GetEnvironmentVariableW(L"NVRT_T",w,32); CK(k==5 && w[4]==0x3bb); }
  noctivue_rt_sleep_ms(0); noctivue_rt_sleep_ms(20);
  fflush(stdout);
  noctivue_rt_print(L("P;")); noctivue_rt_io_write(L("W;")); noctivue_rt_io_writeln(L("L \xc3\xa9")); noctivue_rt_print(0); noctivue_rt_log_emit(L("info"),L("to-stderr"));
  printf("checks: %d, failed: %d\n",checks,fails); return fails||bad;
}
