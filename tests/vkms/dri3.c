// Guest only. Exercise the same DRI3 file descriptor exchange an X11 game needs.
#include <assert.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <png.h>
#include <sys/wait.h>
#include <GL/glx.h>
#include <xcb/dri3.h>
#include <xf86drm.h>

// Verify that the imported XWayland buffer reaches the PickleDE framebuffer.
static int composited(int x, int y, int red, int blue) {
    char left[20],top[20];
    snprintf(left,sizeof left,"%d",x);
    snprintf(top,sizeof top,"%d",y);
    int fds[2];
    assert(pipe(fds)==0);
    pid_t pid=fork();
    assert(pid>=0);
    if(!pid){
        dup2(fds[1],STDOUT_FILENO);
        close(fds[0]); close(fds[1]);
        setenv("WAYLAND_DISPLAY","picklede-0",1);
        execl("/picklede","picklede","--ctl","screenshot",left,top,"1","1",(char *)NULL);
        _exit(127);
    }
    close(fds[1]);
    FILE *image=fdopen(fds[0],"r");
    png_image shot={.version=PNG_IMAGE_VERSION};
    assert(image && png_image_begin_read_from_stdio(&shot,image) && shot.width==1 && shot.height==1);
    shot.format=PNG_FORMAT_RGB;
    unsigned char pixel[3]={0};
    assert(png_image_finish_read(&shot,NULL,pixel,0,NULL));
    png_image_free(&shot);
    fclose(image);
    int status;
    assert(waitpid(pid,&status,0)==pid && WIFEXITED(status) && WEXITSTATUS(status)==0);
    fprintf(stderr,"Composited RGB @%d,%d = %u %u %u\n",x,y,pixel[0],pixel[1],pixel[2]);
    return pixel[0]==red && abs((int)pixel[1]-128)<=1 && pixel[2]==blue;
}

#include "present.h"
int main(int argc, char **argv) {
    if (argc!=2 || !getenv("PICKLEDE_TEST_GUEST") || access("/virtio_gpu.ko",R_OK)) return 2;
    xcb_connection_t *c = xcb_connect(argv[1],NULL);
    assert(c && !xcb_connection_has_error(c));
    const xcb_query_extension_reply_t *ext=xcb_get_extension_data(c,&xcb_dri3_id);
    assert(ext && ext->present);
    xcb_window_t root=xcb_setup_roots_iterator(xcb_get_setup(c)).data->root;
    xcb_dri3_open_reply_t *reply=xcb_dri3_open_reply(c,xcb_dri3_open(c,root,0),NULL);
    assert(reply && reply->nfd==1);
    int fd=xcb_dri3_open_reply_fds(c,reply)[0];
    drmVersionPtr version=drmGetVersion(fd);
    assert(version && strcmp(version->name,"virtio_gpu")==0);
    fprintf(stderr,"XWayland DRI3 opened %s\n",version->name);
    drmFreeVersion(version);
    close(fd);
    free(reply);
    xcb_disconnect(c);

    Display *d=XOpenDisplay(argv[1]);
    assert(d);
    int attr[]={GLX_RGBA,GLX_DOUBLEBUFFER,GLX_RED_SIZE,8,GLX_GREEN_SIZE,8,GLX_BLUE_SIZE,8,None};
    XVisualInfo *visual=glXChooseVisual(d, DefaultScreen(d), attr);
    assert(visual);
    XSetWindowAttributes attrs={.colormap=XCreateColormap(d,DefaultRootWindow(d),visual->visual,AllocNone)};
    Window w=XCreateWindow(d,DefaultRootWindow(d),0,0,320,240,0,visual->depth,InputOutput,visual->visual,CWColormap,&attrs);
    XMapWindow(d,w);
    XSync(d,False);
    GLXContext context=glXCreateContext(d,visual,NULL,True);
    assert(context && glXMakeCurrent(d,w,context) && glXIsDirect(d,context));
    const char *driver=(const char *)glGetString(GL_RENDERER);
    fprintf(stderr,"GLX renderer: %s\n",driver ? driver : "(none)");
    assert(driver && strstr(driver,"virgl"));
    XWindowAttributes shape;
    Window child;
    int x,y;
    for(int i=0;i<5;i++){
        XSync(d,False);
        assert(XGetWindowAttributes(d,w,&shape));
        glViewport(0,0,shape.width,shape.height);
        glClearColor((float)(i&1),0.5f,0.0f,1.0f);
        glClear(GL_COLOR_BUFFER_BIT);
        glEnable(GL_SCISSOR_TEST);
        glScissor(0,shape.height/2,shape.width,shape.height/2);
        glClearColor(1.0f,0.5f,0.0f,1.0f);
        glClear(GL_COLOR_BUFFER_BIT);
        glDisable(GL_SCISSOR_TEST);
        unsigned char rgb[3]={0};
        glReadPixels(8,shape.height-10,1,1,GL_RGB,GL_UNSIGNED_BYTE,rgb);
        assert(rgb[0]==255 && rgb[2]==0);
        glXSwapBuffers(d,w);
        glFinish();
        assert(glGetError()==GL_NO_ERROR);
    }
    XSync(d,False);
    usleep(100000);
    assert(XTranslateCoordinates(d,w,DefaultRootWindow(d),0,0,&x,&y,&child));
    fprintf(stderr,"GLX window %dx%d+%d+%d\n",shape.width,shape.height,x,y);
    assert(composited(x+30,y+30,255,0));
    assert(composited(x+30,y+shape.height-30,0,0));
    glXMakeCurrent(d,None,NULL);
    glXDestroyContext(d,context);
    XDestroyWindow(d,w);
    XCloseDisplay(d);
    fprintf(stderr,"XWayland DRI3 and accelerated GLX swap PASS\n");
    present_vulkan(argv[1]);
    return 0;
}
