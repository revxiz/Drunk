/* Regression tests for ATL's Vulkan ETC2 emulation layer (vulkan_etc2.c).
 * Compiles the real vulkan_etc2.c + etc2_transcode.c against a strict mock Vulkan ICD
 * that enforces Vulkan synchronization/mapping/alignment rules and handle recycling. */

#define _GNU_SOURCE
#include <assert.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <unistd.h>
#include <vulkan/vulkan.h>

#include "etc2_transcode.h"
#include "vulkan_etc2.h"

/* ---------------- Strict Mock Vulkan ICD ---------------- */

#define MOCK_ATOM_SIZE 64
#define MAX_MOCK_MEMS  32

struct mock_mem {
	VkDeviceMemory handle;
	VkDevice device;
	uint8_t *buf;
	VkDeviceSize size;
	bool host_visible;
	bool coherent;
	bool mapped;
	VkDeviceSize map_offset;
	VkDeviceSize map_size;
	int map_calls;
	int unmap_calls;
	int flush_calls;
	int flush_after_unmap_errors;
	int double_map_errors;
	int unmap_when_unmapped_errors;
	int bad_flush_align_errors;
};

static pthread_mutex_t icd_lock = PTHREAD_MUTEX_INITIALIZER;
static struct mock_mem mock_mems[MAX_MOCK_MEMS];
static int mock_mem_count = 0;

static VkFormat last_created_image_format = VK_FORMAT_UNDEFINED;
static uint32_t last_created_view_format_count = 0;
static VkFormat last_created_view_formats[32];

static struct mock_mem *find_mem_locked(VkDeviceMemory mem)
{
	for (int i = 0; i < mock_mem_count; i++) {
		if (mock_mems[i].handle == mem)
			return &mock_mems[i];
	}
	return NULL;
}

static void reset_mock_mems(void)
{
	pthread_mutex_lock(&icd_lock);
	for (int i = 0; i < mock_mem_count; i++)
		free(mock_mems[i].buf);
	mock_mem_count = 0;
	pthread_mutex_unlock(&icd_lock);
}

/* Mocked global loader symbols that vulkan_etc2.c calls directly */

void VKAPI_CALL vkGetPhysicalDeviceFeatures(VkPhysicalDevice phys, VkPhysicalDeviceFeatures *features)
{
	(void)phys;
	memset(features, 0, sizeof(*features));
	features->textureCompressionBC = VK_TRUE;
	features->textureCompressionETC2 = VK_FALSE;
}

void VKAPI_CALL vkGetPhysicalDeviceMemoryProperties(VkPhysicalDevice phys, VkPhysicalDeviceMemoryProperties *props)
{
	(void)phys;
	memset(props, 0, sizeof(*props));
	props->memoryTypeCount = 3;
	/* type 0: device-local only (not host visible) */
	props->memoryTypes[0].propertyFlags = VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT;
	/* type 1: host-visible, NON-coherent */
	props->memoryTypes[1].propertyFlags = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT;
	/* type 2: host-visible, coherent */
	props->memoryTypes[2].propertyFlags = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
}

void VKAPI_CALL vkGetPhysicalDeviceProperties(VkPhysicalDevice phys, VkPhysicalDeviceProperties *props)
{
	(void)phys;
	memset(props, 0, sizeof(*props));
	props->limits.nonCoherentAtomSize = MOCK_ATOM_SIZE;
}

VkResult VKAPI_CALL vkMapMemory(VkDevice device, VkDeviceMemory memory, VkDeviceSize offset, VkDeviceSize size, VkMemoryMapFlags flags, void **data)
{
	(void)flags;
	pthread_mutex_lock(&icd_lock);
	struct mock_mem *m = find_mem_locked(memory);
	assert(m != NULL && "vkMapMemory on unknown/freed handle");
	assert(m->device == device && "vkMapMemory called with wrong VkDevice");
	assert(m->host_visible && "vkMapMemory called on non-host-visible memory!");
	if (m->mapped) {
		m->double_map_errors++;
		pthread_mutex_unlock(&icd_lock);
		assert(0 && "DOUBLE vkMapMemory on already-mapped VkDeviceMemory!");
		return VK_ERROR_MEMORY_MAP_FAILED;
	}
	assert(offset <= m->size);
	VkDeviceSize map_sz = (size == VK_WHOLE_SIZE) ? (m->size - offset) : size;
	assert(offset + map_sz <= m->size);
	m->mapped = true;
	m->map_offset = offset;
	m->map_size = map_sz;
	m->map_calls++;
	*data = m->buf + offset;
	pthread_mutex_unlock(&icd_lock);
	return VK_SUCCESS;
}

void VKAPI_CALL vkUnmapMemory(VkDevice device, VkDeviceMemory memory)
{
	pthread_mutex_lock(&icd_lock);
	struct mock_mem *m = find_mem_locked(memory);
	assert(m != NULL && "vkUnmapMemory on unknown/freed handle");
	assert(m->device == device && "vkUnmapMemory called with wrong VkDevice");
	if (!m->mapped) {
		m->unmap_when_unmapped_errors++;
		pthread_mutex_unlock(&icd_lock);
		assert(0 && "vkUnmapMemory on unmapped VkDeviceMemory!");
		return;
	}
	m->mapped = false;
	m->map_offset = 0;
	m->map_size = 0;
	m->unmap_calls++;
	pthread_mutex_unlock(&icd_lock);
}

VkResult VKAPI_CALL vkFlushMappedMemoryRanges(VkDevice device, uint32_t count, const VkMappedMemoryRange *ranges)
{
	pthread_mutex_lock(&icd_lock);
	for (uint32_t i = 0; i < count; i++) {
		const VkMappedMemoryRange *r = &ranges[i];
		struct mock_mem *m = find_mem_locked(r->memory);
		assert(m != NULL && "vkFlushMappedMemoryRanges on unknown handle");
		assert(m->device == device && "vkFlushMappedMemoryRanges wrong VkDevice");
		if (!m->mapped) {
			m->flush_after_unmap_errors++;
			pthread_mutex_unlock(&icd_lock);
			assert(0 && "vkFlushMappedMemoryRanges called on UNMAPPED memory!");
			return VK_ERROR_UNKNOWN;
		}
		if ((r->offset % MOCK_ATOM_SIZE) != 0) {
			m->bad_flush_align_errors++;
			pthread_mutex_unlock(&icd_lock);
			assert(0 && "vkFlushMappedMemoryRanges offset not aligned to nonCoherentAtomSize!");
			return VK_ERROR_UNKNOWN;
		}
		if (r->size != VK_WHOLE_SIZE) {
			if (r->size == 0 || ((r->size % MOCK_ATOM_SIZE) != 0 && (r->offset + r->size) != m->size)) {
				m->bad_flush_align_errors++;
				pthread_mutex_unlock(&icd_lock);
				assert(0 && "vkFlushMappedMemoryRanges invalid unaligned size!");
				return VK_ERROR_UNKNOWN;
			}
			assert(r->offset >= m->map_offset && r->offset + r->size <= m->map_offset + m->map_size);
		} else {
			assert(r->offset >= m->map_offset && r->offset <= m->size);
		}
		m->flush_calls++;
	}
	pthread_mutex_unlock(&icd_lock);
	return VK_SUCCESS;
}

/* Mock driver procs wrapped via atl_vk_etc2_wrap */

static VkImage next_image_handle;
static VkDeviceMemory next_mem_handle;

static VkResult VKAPI_CALL mock_create_image(VkDevice device, const VkImageCreateInfo *info, const VkAllocationCallbacks *alloc, VkImage *image)
{
	(void)device;
	(void)alloc;
	last_created_image_format = info->format;
	last_created_view_format_count = 0;
	for (const VkBaseInStructure *next = info->pNext; next; next = next->pNext) {
		if (next->sType == VK_STRUCTURE_TYPE_IMAGE_FORMAT_LIST_CREATE_INFO) {
			const VkImageFormatListCreateInfo *list = (const VkImageFormatListCreateInfo *)next;
			last_created_view_format_count = list->viewFormatCount;
			for (uint32_t i = 0; i < list->viewFormatCount && i < 32; i++)
				last_created_view_formats[i] = list->pViewFormats[i];
		}
	}
	*image = next_image_handle;
	return VK_SUCCESS;
}

static void VKAPI_CALL mock_destroy_image(VkDevice device, VkImage image, const VkAllocationCallbacks *alloc)
{
	(void)device; (void)image; (void)alloc;
}

static VkResult VKAPI_CALL mock_allocate_memory(VkDevice device, const VkMemoryAllocateInfo *info, const VkAllocationCallbacks *alloc, VkDeviceMemory *memory)
{
	(void)alloc;
	pthread_mutex_lock(&icd_lock);
	assert(mock_mem_count < MAX_MOCK_MEMS);
	/* Replace existing slot if handle is recycled */
	struct mock_mem *m = find_mem_locked(next_mem_handle);
	if (!m)
		m = &mock_mems[mock_mem_count++];
	else
		free(m->buf);
	memset(m, 0, sizeof(*m));
	m->handle = next_mem_handle;
	m->device = device;
	m->size = info->allocationSize;
	m->buf = calloc(1, info->allocationSize);
	assert(m->buf != NULL);
	m->host_visible = (info->memoryTypeIndex != 0);
	m->coherent = (info->memoryTypeIndex == 2);
	*memory = m->handle;
	pthread_mutex_unlock(&icd_lock);
	return VK_SUCCESS;
}

static void VKAPI_CALL mock_free_memory(VkDevice device, VkDeviceMemory memory, const VkAllocationCallbacks *alloc)
{
	(void)device; (void)alloc;
	pthread_mutex_lock(&icd_lock);
	struct mock_mem *m = find_mem_locked(memory);
	if (m) {
		assert(!m->mapped && "vkFreeMemory called while memory still mapped!");
		free(m->buf);
		*m = mock_mems[--mock_mem_count];
	}
	pthread_mutex_unlock(&icd_lock);
}

static VkResult VKAPI_CALL mock_bind_buffer_memory(VkDevice device, VkBuffer buffer, VkDeviceMemory memory, VkDeviceSize offset)
{
	(void)device; (void)buffer; (void)memory; (void)offset;
	return VK_SUCCESS;
}

static void VKAPI_CALL mock_destroy_buffer(VkDevice device, VkBuffer buffer, const VkAllocationCallbacks *alloc)
{
	(void)device; (void)buffer; (void)alloc;
}

static void VKAPI_CALL mock_copy_buffer_to_image(VkCommandBuffer cmd, VkBuffer buf, VkImage img, VkImageLayout layout, uint32_t count, const VkBufferImageCopy *regions)
{
	(void)cmd; (void)buf; (void)img; (void)layout; (void)count; (void)regions;
}

static void VKAPI_CALL mock_copy_buffer_to_image2(VkCommandBuffer cmd, const VkCopyBufferToImageInfo2 *info)
{
	(void)cmd; (void)info;
}

static VkCommandBuffer next_cmd_handles[8];
static VkResult VKAPI_CALL mock_allocate_command_buffers(VkDevice device, const VkCommandBufferAllocateInfo *info, VkCommandBuffer *cmds)
{
	(void)device;
	for (uint32_t i = 0; i < info->commandBufferCount; i++)
		cmds[i] = next_cmd_handles[i];
	return VK_SUCCESS;
}

static VkResult VKAPI_CALL mock_begin_command_buffer(VkCommandBuffer cmd, const VkCommandBufferBeginInfo *info)
{
	(void)cmd; (void)info;
	return VK_SUCCESS;
}

static VkResult VKAPI_CALL mock_reset_command_buffer(VkCommandBuffer cmd, VkCommandBufferResetFlags flags)
{
	(void)cmd; (void)flags;
	return VK_SUCCESS;
}

static void VKAPI_CALL mock_free_command_buffers(VkDevice device, VkCommandPool pool, uint32_t count, const VkCommandBuffer *cmds)
{
	(void)device; (void)pool; (void)count; (void)cmds;
}

static VkResult VKAPI_CALL mock_reset_command_pool(VkDevice device, VkCommandPool pool, VkCommandPoolResetFlags flags)
{
	(void)device; (void)pool; (void)flags;
	return VK_SUCCESS;
}

static void VKAPI_CALL mock_destroy_command_pool(VkDevice device, VkCommandPool pool, const VkAllocationCallbacks *alloc)
{
	(void)device; (void)pool; (void)alloc;
}

static VkResult VKAPI_CALL mock_queue_submit(VkQueue queue, uint32_t count, const VkSubmitInfo *submits, VkFence fence)
{
	(void)queue; (void)count; (void)submits; (void)fence;
	return VK_SUCCESS;
}

static VkResult VKAPI_CALL mock_queue_submit2(VkQueue queue, uint32_t count, const VkSubmitInfo2 *submits, VkFence fence)
{
	(void)queue; (void)count; (void)submits; (void)fence;
	return VK_SUCCESS;
}

static void VKAPI_CALL mock_destroy_device(VkDevice device, const VkAllocationCallbacks *alloc)
{
	(void)device; (void)alloc;
}

PFN_vkVoidFunction VKAPI_CALL vkGetDeviceProcAddr(VkDevice device, const char *pName)
{
	(void)device;
	if (!strcmp(pName, "vkMapMemory"))
		return (PFN_vkVoidFunction)vkMapMemory;
	if (!strcmp(pName, "vkUnmapMemory"))
		return (PFN_vkVoidFunction)vkUnmapMemory;
	if (!strcmp(pName, "vkFlushMappedMemoryRanges"))
		return (PFN_vkVoidFunction)vkFlushMappedMemoryRanges;
	return NULL;
}

/* Wrapped pointers populated through atl_vk_etc2_wrap */
static PFN_vkDestroyDevice w_destroy_device;
static PFN_vkCreateImage w_create_image;
static PFN_vkDestroyImage w_destroy_image;
static PFN_vkAllocateMemory w_allocate_memory;
static PFN_vkFreeMemory w_free_memory;
static PFN_vkMapMemory w_map_memory;
static PFN_vkUnmapMemory w_unmap_memory;
static PFN_vkBindBufferMemory w_bind_buffer_memory;
static PFN_vkDestroyBuffer w_destroy_buffer;
static PFN_vkCmdCopyBufferToImage w_copy_buffer_to_image;
static PFN_vkCmdCopyBufferToImage2 w_copy_buffer_to_image2;
static PFN_vkAllocateCommandBuffers w_allocate_command_buffers;
static PFN_vkBeginCommandBuffer w_begin_command_buffer;
static PFN_vkResetCommandBuffer w_reset_command_buffer;
static PFN_vkFreeCommandBuffers w_free_command_buffers;
static PFN_vkResetCommandPool w_reset_command_pool;
static PFN_vkDestroyCommandPool w_destroy_command_pool;
static PFN_vkQueueSubmit w_queue_submit;
static PFN_vkQueueSubmit2 w_queue_submit2;

static void init_wrappers(void)
{
	w_destroy_device = (PFN_vkDestroyDevice)atl_vk_etc2_wrap("vkDestroyDevice", (PFN_vkVoidFunction)mock_destroy_device);
	w_create_image = (PFN_vkCreateImage)atl_vk_etc2_wrap("vkCreateImage", (PFN_vkVoidFunction)mock_create_image);
	w_destroy_image = (PFN_vkDestroyImage)atl_vk_etc2_wrap("vkDestroyImage", (PFN_vkVoidFunction)mock_destroy_image);
	w_allocate_memory = (PFN_vkAllocateMemory)atl_vk_etc2_wrap("vkAllocateMemory", (PFN_vkVoidFunction)mock_allocate_memory);
	w_free_memory = (PFN_vkFreeMemory)atl_vk_etc2_wrap("vkFreeMemory", (PFN_vkVoidFunction)mock_free_memory);
	w_map_memory = (PFN_vkMapMemory)atl_vk_etc2_wrap("vkMapMemory", (PFN_vkVoidFunction)vkMapMemory);
	w_unmap_memory = (PFN_vkUnmapMemory)atl_vk_etc2_wrap("vkUnmapMemory", (PFN_vkVoidFunction)vkUnmapMemory);
	w_bind_buffer_memory = (PFN_vkBindBufferMemory)atl_vk_etc2_wrap("vkBindBufferMemory", (PFN_vkVoidFunction)mock_bind_buffer_memory);
	w_destroy_buffer = (PFN_vkDestroyBuffer)atl_vk_etc2_wrap("vkDestroyBuffer", (PFN_vkVoidFunction)mock_destroy_buffer);
	w_copy_buffer_to_image = (PFN_vkCmdCopyBufferToImage)atl_vk_etc2_wrap("vkCmdCopyBufferToImage", (PFN_vkVoidFunction)mock_copy_buffer_to_image);
	w_copy_buffer_to_image2 = (PFN_vkCmdCopyBufferToImage2)atl_vk_etc2_wrap("vkCmdCopyBufferToImage2", (PFN_vkVoidFunction)mock_copy_buffer_to_image2);
	w_allocate_command_buffers = (PFN_vkAllocateCommandBuffers)atl_vk_etc2_wrap("vkAllocateCommandBuffers", (PFN_vkVoidFunction)mock_allocate_command_buffers);
	w_begin_command_buffer = (PFN_vkBeginCommandBuffer)atl_vk_etc2_wrap("vkBeginCommandBuffer", (PFN_vkVoidFunction)mock_begin_command_buffer);
	w_reset_command_buffer = (PFN_vkResetCommandBuffer)atl_vk_etc2_wrap("vkResetCommandBuffer", (PFN_vkVoidFunction)mock_reset_command_buffer);
	w_free_command_buffers = (PFN_vkFreeCommandBuffers)atl_vk_etc2_wrap("vkFreeCommandBuffers", (PFN_vkVoidFunction)mock_free_command_buffers);
	w_reset_command_pool = (PFN_vkResetCommandPool)atl_vk_etc2_wrap("vkResetCommandPool", (PFN_vkVoidFunction)mock_reset_command_pool);
	w_destroy_command_pool = (PFN_vkDestroyCommandPool)atl_vk_etc2_wrap("vkDestroyCommandPool", (PFN_vkVoidFunction)mock_destroy_command_pool);
	w_queue_submit = (PFN_vkQueueSubmit)atl_vk_etc2_wrap("vkQueueSubmit", (PFN_vkVoidFunction)mock_queue_submit);
	w_queue_submit2 = (PFN_vkQueueSubmit2)atl_vk_etc2_wrap("vkQueueSubmit2", (PFN_vkVoidFunction)mock_queue_submit2);
}

static void fill_etc2_rgb8_pattern(uint8_t *dst, size_t blocks, uint8_t seed)
{
	for (size_t i = 0; i < blocks; i++) {
		uint8_t *b = dst + i * 8;
		b[0] = (uint8_t)(seed + i);
		b[1] = (uint8_t)(0x40 + seed);
		b[2] = (uint8_t)(0x80 + seed);
		b[3] = 0x02; /* diff bit set */
		b[4] = 0x12;
		b[5] = 0x34;
		b[6] = 0x56;
		b[7] = 0x78;
	}
}

/* ---------------- Test 1: Multi-device destroy & recycled handles ---------------- */
static void test_device_destroy_and_handle_recycling(void)
{
	VkPhysicalDevice phys = (VkPhysicalDevice)(uintptr_t)0x1001;
	VkDevice dev1 = (VkDevice)(uintptr_t)0x2001;
	VkDevice dev2 = (VkDevice)(uintptr_t)0x2002;
	VkQueue queue = (VkQueue)(uintptr_t)0x3001;
	VkCommandPool pool = (VkCommandPool)(uintptr_t)0x4001;
	VkBuffer buf = (VkBuffer)(uintptr_t)0x5001;
	VkImage recycled_img = (VkImage)(uintptr_t)0x6001;
	VkDeviceMemory recycled_mem = (VkDeviceMemory)(uintptr_t)0x7001;
	VkCommandBuffer recycled_cmd = (VkCommandBuffer)(uintptr_t)0x8001;

	atl_vk_etc2_device_created(phys, dev1);

	/* Allocate ETC2 image, host-visible memory, buffer, and record an unsubmitted upload on dev1 */
	next_image_handle = recycled_img;
	VkImageCreateInfo etc_ci = {.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .format = VK_FORMAT_ETC2_R8G8B8_UNORM_BLOCK};
	VkImage img1 = VK_NULL_HANDLE;
	assert(w_create_image(dev1, &etc_ci, NULL, &img1) == VK_SUCCESS);
	assert(last_created_image_format == VK_FORMAT_BC1_RGB_UNORM_BLOCK);

	next_mem_handle = recycled_mem;
	VkMemoryAllocateInfo alloc1 = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .allocationSize = 256, .memoryTypeIndex = 1};
	VkDeviceMemory mem1 = VK_NULL_HANDLE;
	assert(w_allocate_memory(dev1, &alloc1, NULL, &mem1) == VK_SUCCESS);
	assert(w_bind_buffer_memory(dev1, buf, mem1, 0) == VK_SUCCESS);

	next_cmd_handles[0] = recycled_cmd;
	VkCommandBufferAllocateInfo cb_ai = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, .commandPool = pool, .commandBufferCount = 1};
	VkCommandBuffer cmd1 = VK_NULL_HANDLE;
	assert(w_allocate_command_buffers(dev1, &cb_ai, &cmd1) == VK_SUCCESS);

	VkBufferImageCopy region = {.bufferOffset = 0, .imageSubresource = {.layerCount = 1}, .imageExtent = {8, 8, 1}};
	w_copy_buffer_to_image(cmd1, buf, img1, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &region);

	/* Destroy dev1 WITHOUT destroying img1/mem1/cmd1 first (realistic on DEVICE_LOST recovery) */
	w_destroy_device(dev1, NULL);
	reset_mock_mems();

	/* Now create dev2 and recycle the EXACT SAME handles for non-ETC2 image & device-local memory */
	atl_vk_etc2_device_created(phys, dev2);

	next_image_handle = recycled_img;
	VkImageCreateInfo rgba_ci = {.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .format = VK_FORMAT_R8G8B8A8_UNORM};
	VkImage img2 = VK_NULL_HANDLE;
	assert(w_create_image(dev2, &rgba_ci, NULL, &img2) == VK_SUCCESS);
	assert(last_created_image_format == VK_FORMAT_R8G8B8A8_UNORM);

	/* Recycled handle as device-local (type 0, NOT host visible) */
	next_mem_handle = recycled_mem;
	VkMemoryAllocateInfo devlocal_alloc = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .allocationSize = 256, .memoryTypeIndex = 0};
	VkDeviceMemory mem2 = VK_NULL_HANDLE;
	assert(w_allocate_memory(dev2, &devlocal_alloc, NULL, &mem2) == VK_SUCCESS);
	assert(w_bind_buffer_memory(dev2, buf, mem2, 0) == VK_SUCCESS);

	/* Put sentinel bytes into mock memory and submit recycled_cmd -> MUST NOT touch or map mem2 */
	uint8_t sentinel[256];
	memset(sentinel, 0xA5, sizeof(sentinel));
	memcpy(mock_mems[0].buf, sentinel, sizeof(sentinel));

	next_cmd_handles[0] = recycled_cmd;
	VkCommandBuffer cmd2 = VK_NULL_HANDLE;
	assert(w_allocate_command_buffers(dev2, &cb_ai, &cmd2) == VK_SUCCESS);
	w_copy_buffer_to_image(cmd2, buf, img2, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &region);

	VkSubmitInfo si = {.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &cmd2};
	assert(w_queue_submit(queue, 1, &si, VK_NULL_HANDLE) == VK_SUCCESS);
	assert(mock_mems[0].map_calls == 0);
	assert(memcmp(mock_mems[0].buf, sentinel, sizeof(sentinel)) == 0);

	/* Same-device handle reuse: ETC2 -> RGBA8 with identical handle, host-visible -> device-local */
	VkImage reused = (VkImage)(uintptr_t)0x6002;
	next_image_handle = reused;
	assert(w_create_image(dev2, &etc_ci, NULL, &img1) == VK_SUCCESS);
	/* Even without destroy_image, creating a non-ETC2 image with same handle must purge stale entry */
	assert(w_create_image(dev2, &rgba_ci, NULL, &img2) == VK_SUCCESS);

	VkDeviceMemory hv_mem = (VkDeviceMemory)(uintptr_t)0x7002;
	next_mem_handle = hv_mem;
	assert(w_allocate_memory(dev2, &alloc1, NULL, &mem1) == VK_SUCCESS);
	VkBuffer buf2 = (VkBuffer)(uintptr_t)0x5002;
	assert(w_bind_buffer_memory(dev2, buf2, hv_mem, 0) == VK_SUCCESS);
	struct mock_mem *m_hv = find_mem_locked(hv_mem);
	memset(m_hv->buf, 0x5A, 256);
	memset(sentinel, 0x5A, 256);
	w_copy_buffer_to_image(cmd2, buf2, img2, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &region);
	assert(w_queue_submit(queue, 1, &si, VK_NULL_HANDLE) == VK_SUCCESS);
	assert(m_hv->map_calls == 0);
	assert(memcmp(m_hv->buf, sentinel, 256) == 0);

	/* Recycle hv_mem as device-local and upload to a REAL ETC2 image -> must NOT call vkMapMemory */
	next_mem_handle = hv_mem;
	assert(w_allocate_memory(dev2, &devlocal_alloc, NULL, &mem2) == VK_SUCCESS);
	next_image_handle = (VkImage)(uintptr_t)0x6003;
	assert(w_create_image(dev2, &etc_ci, NULL, &img1) == VK_SUCCESS);
	w_copy_buffer_to_image(cmd2, buf2, img1, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &region);
	assert(w_queue_submit(queue, 1, &si, VK_NULL_HANDLE) == VK_SUCCESS);
	assert(find_mem_locked(hv_mem)->map_calls == 0);

	w_destroy_device(dev2, NULL);
	reset_mock_mems();
	printf("PASS: test_device_destroy_and_handle_recycling\n");
}

/* ---------------- Test 2: Multi-upload flush-before-unmap + unaligned size ---------------- */
static void test_multi_upload_flush_before_unmap(void)
{
	VkPhysicalDevice phys = (VkPhysicalDevice)(uintptr_t)0x1001;
	VkDevice dev = (VkDevice)(uintptr_t)0x2010;
	VkQueue queue = (VkQueue)(uintptr_t)0x3010;
	VkCommandPool pool = (VkCommandPool)(uintptr_t)0x4010;
	VkImage img = (VkImage)(uintptr_t)0x6010;
	VkBuffer bufA = (VkBuffer)(uintptr_t)0x5010;
	VkBuffer bufB = (VkBuffer)(uintptr_t)0x5011;
	VkDeviceMemory mem = (VkDeviceMemory)(uintptr_t)0x7010;
	VkCommandBuffer cmd = (VkCommandBuffer)(uintptr_t)0x8010;

	atl_vk_etc2_device_created(phys, dev);

	next_image_handle = img;
	VkImageCreateInfo etc_ci = {.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .format = VK_FORMAT_ETC2_R8G8B8_UNORM_BLOCK};
	assert(w_create_image(dev, &etc_ci, NULL, &img) == VK_SUCCESS);

	/* Non-coherent (type 1), intentionally NOT a multiple of MOCK_ATOM_SIZE (64): 160 bytes */
	next_mem_handle = mem;
	VkMemoryAllocateInfo alloc = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .allocationSize = 160, .memoryTypeIndex = 1};
	assert(w_allocate_memory(dev, &alloc, NULL, &mem) == VK_SUCCESS);
	assert(w_bind_buffer_memory(dev, bufA, mem, 0) == VK_SUCCESS);
	assert(w_bind_buffer_memory(dev, bufB, mem, 128) == VK_SUCCESS);

	/* Prepare two distinct ETC2 uploads in the SAME unmapped non-coherent memory */
	struct mock_mem *m = find_mem_locked(mem);
	fill_etc2_rgb8_pattern(m->buf + 0, 4, 0x10);   /* bytes 0..32 */
	fill_etc2_rgb8_pattern(m->buf + 128, 4, 0x30); /* bytes 128..160 (ends at unaligned mem_size=160) */

	uint8_t expectedA[32], expectedB[32];
	memcpy(expectedA, m->buf + 0, 32);
	memcpy(expectedB, m->buf + 128, 32);
	etc2_transcode_blocks(ETC2_KIND_RGB8, expectedA, 4);
	etc2_transcode_blocks(ETC2_KIND_RGB8, expectedB, 4);

	next_cmd_handles[0] = cmd;
	VkCommandBufferAllocateInfo cb_ai = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, .commandPool = pool, .commandBufferCount = 1};
	assert(w_allocate_command_buffers(dev, &cb_ai, &cmd) == VK_SUCCESS);

	VkBufferImageCopy r = {.bufferOffset = 0, .imageSubresource = {.layerCount = 1}, .imageExtent = {8, 8, 1}};
	w_copy_buffer_to_image(cmd, bufA, img, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &r);
	w_copy_buffer_to_image(cmd, bufB, img, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &r);

	/* Previously this unmapped on upload 0 and flushed UNMAPPED memory on upload 1! */
	VkSubmitInfo si = {.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &cmd};
	assert(w_queue_submit(queue, 1, &si, VK_NULL_HANDLE) == VK_SUCCESS);

	assert(!m->mapped);
	assert(m->map_calls == 1);
	assert(m->unmap_calls == 1);
	assert(m->flush_calls == 2);
	assert(m->flush_after_unmap_errors == 0);
	assert(m->double_map_errors == 0);
	assert(m->bad_flush_align_errors == 0);
	assert(memcmp(m->buf + 0, expectedA, 32) == 0);
	assert(memcmp(m->buf + 128, expectedB, 32) == 0);

	w_destroy_device(dev, NULL);
	reset_mock_mems();
	printf("PASS: test_multi_upload_flush_before_unmap\n");
}

/* ---------------- Test 3: Concurrent vkQueueSubmit + vkMapMemory/vkUnmapMemory stress ---------------- */
struct stress_ctx {
	VkDevice dev;
	VkQueue queue;
	VkImage img;
	VkBuffer buf;
	VkDeviceMemory mem;
	atomic_bool stop;
};

static void *submit_worker(void *arg)
{
	struct stress_ctx *ctx = arg;
	uintptr_t tid = (uintptr_t)pthread_self();
	VkCommandBuffer cmd = (VkCommandBuffer)(0x900000 | (tid & 0xFFFF));
	for (int iter = 0; iter < 120; iter++) {
		VkBufferImageCopy r = {
			.bufferOffset = (VkDeviceSize)((iter % 4) * 64),
			.imageSubresource = {.layerCount = 1},
			.imageExtent = {8, 8, 1},
		};
		w_copy_buffer_to_image(cmd, ctx->buf, ctx->img, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &r);
		VkSubmitInfo si = {.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &cmd};
		assert(w_queue_submit(ctx->queue, 1, &si, VK_NULL_HANDLE) == VK_SUCCESS);
	}
	return NULL;
}

static void *mapper_worker(void *arg)
{
	struct stress_ctx *ctx = arg;
	while (!atomic_load(&ctx->stop)) {
		void *ptr = NULL;
		assert(w_map_memory(ctx->dev, ctx->mem, 0, VK_WHOLE_SIZE, 0, &ptr) == VK_SUCCESS);
		assert(ptr != NULL);
		w_unmap_memory(ctx->dev, ctx->mem);
	}
	return NULL;
}

static void test_concurrent_submit_and_map_stress(void)
{
	VkPhysicalDevice phys = (VkPhysicalDevice)(uintptr_t)0x1001;
	struct stress_ctx ctx = {
		.dev = (VkDevice)(uintptr_t)0x2020,
		.queue = (VkQueue)(uintptr_t)0x3020,
		.img = (VkImage)(uintptr_t)0x6020,
		.buf = (VkBuffer)(uintptr_t)0x5020,
		.mem = (VkDeviceMemory)(uintptr_t)0x7020,
	};
	atomic_init(&ctx.stop, false);

	atl_vk_etc2_device_created(phys, ctx.dev);
	next_image_handle = ctx.img;
	VkImageCreateInfo etc_ci = {.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .format = VK_FORMAT_ETC2_R8G8B8_UNORM_BLOCK};
	assert(w_create_image(ctx.dev, &etc_ci, NULL, &ctx.img) == VK_SUCCESS);

	next_mem_handle = ctx.mem;
	VkMemoryAllocateInfo alloc = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .allocationSize = 512, .memoryTypeIndex = 1};
	assert(w_allocate_memory(ctx.dev, &alloc, NULL, &ctx.mem) == VK_SUCCESS);
	assert(w_bind_buffer_memory(ctx.dev, ctx.buf, ctx.mem, 0) == VK_SUCCESS);

	pthread_t submitters[4], mapper;
	assert(pthread_create(&mapper, NULL, mapper_worker, &ctx) == 0);
	for (int i = 0; i < 4; i++)
		assert(pthread_create(&submitters[i], NULL, submit_worker, &ctx) == 0);
	for (int i = 0; i < 4; i++)
		pthread_join(submitters[i], NULL);
	atomic_store(&ctx.stop, true);
	pthread_join(mapper, NULL);

	struct mock_mem *m = find_mem_locked(ctx.mem);
	assert(!m->mapped);
	assert(m->double_map_errors == 0);
	assert(m->unmap_when_unmapped_errors == 0);
	assert(m->flush_after_unmap_errors == 0);

	w_destroy_device(ctx.dev, NULL);
	reset_mock_mems();
	printf("PASS: test_concurrent_submit_and_map_stress\n");
}

/* ---------------- Test 4: Command buffer / command pool reset & destroy ---------------- */
static void test_command_buffer_and_pool_lifecycle(void)
{
	VkPhysicalDevice phys = (VkPhysicalDevice)(uintptr_t)0x1001;
	VkDevice dev = (VkDevice)(uintptr_t)0x2030;
	VkQueue queue = (VkQueue)(uintptr_t)0x3030;
	VkCommandPool poolA = (VkCommandPool)(uintptr_t)0x4030;
	VkCommandPool poolB = (VkCommandPool)(uintptr_t)0x4031;
	VkImage img = (VkImage)(uintptr_t)0x6030;
	VkBuffer buf = (VkBuffer)(uintptr_t)0x5030;
	VkDeviceMemory mem = (VkDeviceMemory)(uintptr_t)0x7030;
	VkCommandBuffer cmdA = (VkCommandBuffer)(uintptr_t)0x8030;
	VkCommandBuffer cmdB = (VkCommandBuffer)(uintptr_t)0x8031;

	atl_vk_etc2_device_created(phys, dev);
	next_image_handle = img;
	VkImageCreateInfo etc_ci = {.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .format = VK_FORMAT_ETC2_R8G8B8_UNORM_BLOCK};
	assert(w_create_image(dev, &etc_ci, NULL, &img) == VK_SUCCESS);

	next_mem_handle = mem;
	VkMemoryAllocateInfo alloc = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .allocationSize = 256, .memoryTypeIndex = 2};
	assert(w_allocate_memory(dev, &alloc, NULL, &mem) == VK_SUCCESS);
	assert(w_bind_buffer_memory(dev, buf, mem, 0) == VK_SUCCESS);

	struct mock_mem *m = find_mem_locked(mem);
	uint8_t sentinel[64];
	memset(sentinel, 0xCC, sizeof(sentinel));
	memcpy(m->buf, sentinel, sizeof(sentinel));

	next_cmd_handles[0] = cmdA;
	VkCommandBufferAllocateInfo aiA = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, .commandPool = poolA, .commandBufferCount = 1};
	assert(w_allocate_command_buffers(dev, &aiA, &cmdA) == VK_SUCCESS);

	next_cmd_handles[0] = cmdB;
	VkCommandBufferAllocateInfo aiB = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, .commandPool = poolB, .commandBufferCount = 1};
	assert(w_allocate_command_buffers(dev, &aiB, &cmdB) == VK_SUCCESS);

	VkBufferImageCopy r = {.bufferOffset = 0, .imageSubresource = {.layerCount = 1}, .imageExtent = {8, 8, 1}};
	VkSubmitInfo siA = {.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &cmdA};
	VkSubmitInfo siB = {.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &cmdB};

	/* 1) vkResetCommandBuffer clears pending */
	w_copy_buffer_to_image(cmdA, buf, img, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &r);
	assert(w_reset_command_buffer(cmdA, 0) == VK_SUCCESS);
	assert(w_queue_submit(queue, 1, &siA, VK_NULL_HANDLE) == VK_SUCCESS);
	assert(m->map_calls == 0 && memcmp(m->buf, sentinel, sizeof(sentinel)) == 0);

	/* 2) vkResetCommandPool clears pending on poolA without touching poolB */
	w_copy_buffer_to_image(cmdA, buf, img, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &r);
	w_copy_buffer_to_image(cmdB, buf, img, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &r);
	assert(w_reset_command_pool(dev, poolA, 0) == VK_SUCCESS);
	assert(w_queue_submit(queue, 1, &siA, VK_NULL_HANDLE) == VK_SUCCESS);
	assert(m->map_calls == 0);

	/* 3) vkDestroyCommandPool clears pending on poolB */
	w_destroy_command_pool(dev, poolB, NULL);
	assert(w_queue_submit(queue, 1, &siB, VK_NULL_HANDLE) == VK_SUCCESS);
	assert(m->map_calls == 0);

	/* 4) vkQueueSubmit2 + vkCmdCopyBufferToImage2 works and batches cleanly */
	VkBufferImageCopy2 r2 = {.sType = VK_STRUCTURE_TYPE_BUFFER_IMAGE_COPY_2, .bufferOffset = 0, .imageSubresource = {.layerCount = 1}, .imageExtent = {8, 8, 1}};
	VkCopyBufferToImageInfo2 c2 = {.sType = VK_STRUCTURE_TYPE_COPY_BUFFER_TO_IMAGE_INFO_2, .srcBuffer = buf, .dstImage = img, .regionCount = 1, .pRegions = &r2};
	fill_etc2_rgb8_pattern(m->buf, 4, 0x22);
	uint8_t exp[32];
	memcpy(exp, m->buf, 32);
	etc2_transcode_blocks(ETC2_KIND_RGB8, exp, 4);
	w_copy_buffer_to_image2(cmdA, &c2);
	VkCommandBufferSubmitInfo cbsi = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_SUBMIT_INFO, .commandBuffer = cmdA};
	VkSubmitInfo2 si2 = {.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO_2, .commandBufferInfoCount = 1, .pCommandBufferInfos = &cbsi};
	assert(w_queue_submit2(queue, 1, &si2, VK_NULL_HANDLE) == VK_SUCCESS);
	assert(memcmp(m->buf, exp, 32) == 0);

	w_destroy_device(dev, NULL);
	reset_mock_mems();
	printf("PASS: test_command_buffer_and_pool_lifecycle\n");
}

/* ---------------- Test 5: Edge cases (0-extent, const pNext non-mutation, worker niceness) ---------------- */
static void test_edge_cases_and_worker_pool(void)
{
	VkPhysicalDevice phys = (VkPhysicalDevice)(uintptr_t)0x1001;
	VkDevice dev = (VkDevice)(uintptr_t)0x2040;
	VkQueue queue = (VkQueue)(uintptr_t)0x3040;
	VkImage img = (VkImage)(uintptr_t)0x6040;
	VkBuffer buf = (VkBuffer)(uintptr_t)0x5040;
	VkDeviceMemory mem = (VkDeviceMemory)(uintptr_t)0x7040;
	VkCommandBuffer cmd = (VkCommandBuffer)(uintptr_t)0x8040;

	/* 1) Const VkPhysicalDeviceFeatures2 at pNext head must NOT be mutated */
	static const VkPhysicalDeviceFeatures2 const_f2 = {
		.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
		.features = {.textureCompressionETC2 = VK_TRUE, .samplerAnisotropy = VK_TRUE},
	};
	VkDeviceCreateInfo dci = {.sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, .pNext = &const_f2};
	struct atl_vk_etc2_device_features_state state;
	atl_vk_etc2_device_features(phys, &dci, &state);
	assert(dci.pNext != &const_f2);
	assert(((const VkPhysicalDeviceFeatures2 *)dci.pNext)->features.textureCompressionETC2 == VK_FALSE);
	assert(((const VkPhysicalDeviceFeatures2 *)dci.pNext)->features.samplerAnisotropy == VK_TRUE);
	assert(const_f2.features.textureCompressionETC2 == VK_TRUE);
	atl_vk_etc2_device_features_restore(&state);

	atl_vk_etc2_device_created(phys, dev);

	/* 2) Const VkImageFormatListCreateInfo (>16 view formats to test heap fallback) must NOT be mutated */
	static const VkFormat const_formats[18] = {
		VK_FORMAT_ETC2_R8G8B8_UNORM_BLOCK, VK_FORMAT_ETC2_R8G8B8_SRGB_BLOCK,
		VK_FORMAT_ETC2_R8G8B8A8_UNORM_BLOCK, VK_FORMAT_ETC2_R8G8B8A8_SRGB_BLOCK,
		VK_FORMAT_EAC_R11_UNORM_BLOCK, VK_FORMAT_EAC_R11_SNORM_BLOCK,
		VK_FORMAT_EAC_R11G11_UNORM_BLOCK, VK_FORMAT_EAC_R11G11_SNORM_BLOCK,
		VK_FORMAT_ETC2_R8G8B8A1_UNORM_BLOCK, VK_FORMAT_ETC2_R8G8B8A1_SRGB_BLOCK,
		VK_FORMAT_R8G8B8A8_UNORM, VK_FORMAT_R8G8B8A8_SRGB,
		VK_FORMAT_ETC2_R8G8B8_UNORM_BLOCK, VK_FORMAT_ETC2_R8G8B8_SRGB_BLOCK,
		VK_FORMAT_ETC2_R8G8B8A8_UNORM_BLOCK, VK_FORMAT_ETC2_R8G8B8A8_SRGB_BLOCK,
		VK_FORMAT_EAC_R11_UNORM_BLOCK, VK_FORMAT_EAC_R11G11_UNORM_BLOCK,
	};
	static const VkImageFormatListCreateInfo const_list = {
		.sType = VK_STRUCTURE_TYPE_IMAGE_FORMAT_LIST_CREATE_INFO,
		.viewFormatCount = 18,
		.pViewFormats = const_formats,
	};
	VkImageCreateInfo ci = {
		.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO,
		.pNext = &const_list,
		.format = VK_FORMAT_ETC2_R8G8B8_UNORM_BLOCK,
	};
	next_image_handle = img;
	assert(w_create_image(dev, &ci, NULL, &img) == VK_SUCCESS);
	assert(const_list.pViewFormats == const_formats);
	assert(last_created_view_format_count == 18);
	assert(last_created_view_formats[0] == VK_FORMAT_BC1_RGB_UNORM_BLOCK);
	assert(last_created_view_formats[17] == VK_FORMAT_BC5_UNORM_BLOCK);

	/* 3) 0-extent VkBufferImageCopy must not underflow or crash */
	next_mem_handle = mem;
	size_t big_blocks = 20480; /* > 8192 so worker thread pool activates */
	VkMemoryAllocateInfo alloc = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .allocationSize = big_blocks * 8, .memoryTypeIndex = 2};
	assert(w_allocate_memory(dev, &alloc, NULL, &mem) == VK_SUCCESS);
	assert(w_bind_buffer_memory(dev, buf, mem, 0) == VK_SUCCESS);

	VkBufferImageCopy zero_r = {.bufferOffset = 0, .imageSubresource = {.layerCount = 1}, .imageExtent = {0, 0, 1}};
	w_copy_buffer_to_image(cmd, buf, img, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &zero_r);
	VkSubmitInfo si = {.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &cmd};
	assert(w_queue_submit(queue, 1, &si, VK_NULL_HANDLE) == VK_SUCCESS);

	/* 4) Large parallel transcode (>16384 blocks) exercises worker pool without changing main thread priority */
	int main_prio_before = getpriority(PRIO_PROCESS, 0);
	struct mock_mem *m = find_mem_locked(mem);
	fill_etc2_rgb8_pattern(m->buf, big_blocks, 0x44);
	uint8_t *expected = malloc(big_blocks * 8);
	assert(expected != NULL);
	memcpy(expected, m->buf, big_blocks * 8);
	etc2_transcode_blocks(ETC2_KIND_RGB8, expected, big_blocks);

	/* 128 x 160 blocks = 20480 blocks -> 512 x 640 pixels */
	VkBufferImageCopy big_r = {.bufferOffset = 0, .imageSubresource = {.layerCount = 1}, .imageExtent = {512, 640, 1}};
	w_copy_buffer_to_image(cmd, buf, img, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &big_r);
	assert(w_queue_submit(queue, 1, &si, VK_NULL_HANDLE) == VK_SUCCESS);
	assert(memcmp(m->buf, expected, big_blocks * 8) == 0);
	assert(getpriority(PRIO_PROCESS, 0) == main_prio_before);

	free(expected);
	w_destroy_device(dev, NULL);
	reset_mock_mems();
	printf("PASS: test_edge_cases_and_worker_pool\n");
}

int main(void)
{
	init_wrappers();
	test_device_destroy_and_handle_recycling();
	test_multi_upload_flush_before_unmap();
	test_concurrent_submit_and_map_stress();
	test_command_buffer_and_pool_lifecycle();
	test_edge_cases_and_worker_pool();
	printf("ALL vulkan_etc2_lifecycle_test PASSED\n");
	return 0;
}
