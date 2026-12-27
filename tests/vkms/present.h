// Independent Vulkan XCB presentation smoke test inside the guest.
// Lavapipe exercises the loader, swapchain and XWayland presentation protocol.
#define VK_USE_PLATFORM_XCB_KHR
#include <vulkan/vulkan.h>
#define VK_OK(call) do { VkResult r=(call); if (r!=VK_SUCCESS && r!=VK_SUBOPTIMAL_KHR) { \
    fprintf(stderr, "%s returned %d at %d\n", #call, r, __LINE__); abort(); } } while(0)

static void present_vulkan(const char *display) {
    xcb_connection_t *c=xcb_connect(display,NULL);
    assert(c && !xcb_connection_has_error(c));
    xcb_screen_t *screen=xcb_setup_roots_iterator(xcb_get_setup(c)).data;
    xcb_window_t w=xcb_generate_id(c);
    xcb_create_window(c,screen->root_depth,w,screen->root,0,0,320,240,0,
        XCB_WINDOW_CLASS_INPUT_OUTPUT,screen->root_visual,0,NULL);
    xcb_map_window(c,w);
    xcb_flush(c);
    usleep(100000);
    const char *extensions[]={VK_KHR_SURFACE_EXTENSION_NAME,VK_KHR_XCB_SURFACE_EXTENSION_NAME};
    VkInstance instance;
    VkInstanceCreateInfo ici={.sType=VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
        .enabledExtensionCount=2,.ppEnabledExtensionNames=extensions};
    VK_OK(vkCreateInstance(&ici,NULL,&instance));
    VkXcbSurfaceCreateInfoKHR sci={.sType=VK_STRUCTURE_TYPE_XCB_SURFACE_CREATE_INFO_KHR,.connection=c,.window=w};
    VkSurfaceKHR surface;
    VK_OK(vkCreateXcbSurfaceKHR(instance,&sci,NULL,&surface));
    uint32_t n=1;
    VkPhysicalDevice dev;
    VK_OK(vkEnumeratePhysicalDevices(instance,&n,&dev));
    assert(n==1);
    VkPhysicalDeviceProperties props;
    vkGetPhysicalDeviceProperties(dev,&props);
    fprintf(stderr,"Vulkan WSI on %s\n",props.deviceName);
    VkBool32 present;
    VK_OK(vkGetPhysicalDeviceSurfaceSupportKHR(dev,0,surface,&present));
    assert(present);
    VkSurfaceCapabilitiesKHR caps;
    VK_OK(vkGetPhysicalDeviceSurfaceCapabilitiesKHR(dev,surface,&caps));
    assert(caps.supportedUsageFlags & VK_IMAGE_USAGE_TRANSFER_DST_BIT);
    VkSurfaceFormatKHR formats[128];
    n=128;
    VK_OK(vkGetPhysicalDeviceSurfaceFormatsKHR(dev,surface,&n,formats));
    unsigned choice=0;
    while (choice<n && formats[choice].format!=VK_FORMAT_B8G8R8A8_UNORM) choice++;
    assert(choice<n);
    const char *swap=VK_KHR_SWAPCHAIN_EXTENSION_NAME;
    float priority=1;
    VkDeviceQueueCreateInfo qci={.sType=VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,.queueCount=1,.pQueuePriorities=&priority};
    VkDeviceCreateInfo dci={.sType=VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,.queueCreateInfoCount=1,
        .pQueueCreateInfos=&qci,.enabledExtensionCount=1,.ppEnabledExtensionNames=&swap};
    VkDevice device;
    VK_OK(vkCreateDevice(dev,&dci,NULL,&device));
    VkQueue q;
    vkGetDeviceQueue(device,0,0,&q);
    VkSwapchainCreateInfoKHR ci={.sType=VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR,
        .surface=surface,.minImageCount=caps.minImageCount,.imageFormat=formats[choice].format,
        .imageColorSpace=formats[choice].colorSpace,.imageExtent=caps.currentExtent,
        .imageArrayLayers=1,.imageUsage=VK_IMAGE_USAGE_TRANSFER_DST_BIT,.imageSharingMode=VK_SHARING_MODE_EXCLUSIVE,
        .preTransform=caps.currentTransform,.compositeAlpha=VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR,
        .presentMode=VK_PRESENT_MODE_FIFO_KHR,.clipped=VK_TRUE};
    VkSwapchainKHR chain;
    VK_OK(vkCreateSwapchainKHR(device,&ci,NULL,&chain));
    VkImage images[32];
    n=32;
    VK_OK(vkGetSwapchainImagesKHR(device,chain,&n,images));
    VkFenceCreateInfo fi={.sType=VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
    VkFence ready;
    VK_OK(vkCreateFence(device,&fi,NULL,&ready));
    uint32_t index;
    VK_OK(vkAcquireNextImageKHR(device,chain,5000000000,NULL,ready,&index));
    VK_OK(vkWaitForFences(device,1,&ready,VK_TRUE,5000000000));
    VkCommandPoolCreateInfo pci={.sType=VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO};
    VkCommandPool pool;
    VK_OK(vkCreateCommandPool(device,&pci,NULL,&pool));
    VkCommandBufferAllocateInfo ai={.sType=VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
        .commandPool=pool,.level=VK_COMMAND_BUFFER_LEVEL_PRIMARY,.commandBufferCount=1};
    VkCommandBuffer cmd;
    VK_OK(vkAllocateCommandBuffers(device,&ai,&cmd));
    VkCommandBufferBeginInfo bi={.sType=VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
    VK_OK(vkBeginCommandBuffer(cmd,&bi));
    VkImageMemoryBarrier barrier={.sType=VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,
        .oldLayout=VK_IMAGE_LAYOUT_UNDEFINED,.newLayout=VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
        .srcQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,
        .dstAccessMask=VK_ACCESS_TRANSFER_WRITE_BIT,.image=images[index],
        .subresourceRange={VK_IMAGE_ASPECT_COLOR_BIT,0,1,0,1}};
    vkCmdPipelineBarrier(cmd,VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT,VK_PIPELINE_STAGE_TRANSFER_BIT,0,0,NULL,0,NULL,1,&barrier);
    VkClearColorValue color={.float32={0.0f,0.5f,1.0f,1.0f}};
    vkCmdClearColorImage(cmd,images[index],VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,&color,1,&barrier.subresourceRange);
    barrier.oldLayout=VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
    barrier.newLayout=VK_IMAGE_LAYOUT_PRESENT_SRC_KHR;
    barrier.srcAccessMask=VK_ACCESS_TRANSFER_WRITE_BIT;
    barrier.dstAccessMask=0;
    vkCmdPipelineBarrier(cmd,VK_PIPELINE_STAGE_TRANSFER_BIT,VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT,0,0,NULL,0,NULL,1,&barrier);
    VK_OK(vkEndCommandBuffer(cmd));
    VkSubmitInfo submit={.sType=VK_STRUCTURE_TYPE_SUBMIT_INFO,.commandBufferCount=1,.pCommandBuffers=&cmd};
    VK_OK(vkQueueSubmit(q,1,&submit,VK_NULL_HANDLE));
    VK_OK(vkQueueWaitIdle(q));
    VkPresentInfoKHR info={.sType=VK_STRUCTURE_TYPE_PRESENT_INFO_KHR,.swapchainCount=1,.pSwapchains=&chain,.pImageIndices=&index};
    VK_OK(vkQueuePresentKHR(q,&info));
    VK_OK(vkQueueWaitIdle(q));
    usleep(150000);
    xcb_translate_coordinates_reply_t *where=xcb_translate_coordinates_reply(c,xcb_translate_coordinates(c,w,screen->root,30,30),NULL);
    assert(where && composited(where->dst_x,where->dst_y,0,255));
    free(where);
    vkDestroyCommandPool(device,pool,NULL);
    vkDestroyFence(device,ready,NULL);
    vkDestroySwapchainKHR(device,chain,NULL);
    vkDestroyDevice(device,NULL);
    vkDestroySurfaceKHR(instance,surface,NULL);
    vkDestroyInstance(instance,NULL);
    xcb_destroy_window(c,w);
    xcb_disconnect(c);
    fprintf(stderr,"Vulkan XCB swapchain and composited pixel PASS\n");
}
